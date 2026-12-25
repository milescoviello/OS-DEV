#include "nvgpu.h"
#include "pci.h"
#include "vmm.h"
#include "console.h"
#include "kheap.h"
#include "task.h"
#include "vfs.h"
#include "syscall.h"
#include <stdint.h>
#include <stddef.h>

#define NV_VENDOR       0x10DE
#define NV_PMC_BOOT_0   0x000000

static uint32_t nv_reg_rd(uint32_t reg);
static void     nv_reg_wr(uint32_t reg, uint32_t val);
static unsigned nv_rd16(unsigned off);
static uint32_t nv_rom32(unsigned o);
static int      nvgpu_vbios_pramin(uint8_t *dst, unsigned len);
static int      nv_gpio_reset(uint8_t match);
static void     nv_vram_probe(const char *when);
int             g_nv_exec;
static unsigned g_nv_skipped_vga, g_nv_skipped_i2c, g_nv_skipped_gpio;

static pci_device_t  nv;
static volatile uint8_t *nv_bar0;
static uint32_t      nv_boot0;
static unsigned      g_nv_bitM_off, g_nv_bitM_len, g_nv_bitM_ver;
static unsigned      g_nv_bit_i;
static unsigned      g_nv_img0, g_nv_imgd;
static uint8_t      *nv_rom;
static unsigned      nv_romlen;

static uint64_t bar_probe(const pci_device_t *d, int i, uint64_t *size, int *is64) {
    uint8_t off = (uint8_t)(0x10 + i * 4);
    uint32_t lo = pci_read32(d->bus, d->slot, d->func, off);
    *is64 = 0; *size = 0;
    if (lo == 0) return 0;
    if (lo & 1) return 0;

    int mem64 = ((lo >> 1) & 3) == 2;
    uint32_t hi = mem64 ? pci_read32(d->bus, d->slot, d->func, (uint8_t)(off + 4)) : 0;
    uint64_t base = ((uint64_t)hi << 32) | (lo & ~0xFu);

    uint32_t cmd = pci_read32(d->bus, d->slot, d->func, 0x04);
    pci_write32(d->bus, d->slot, d->func, 0x04, cmd & ~0x2u);

    pci_write32(d->bus, d->slot, d->func, off, 0xFFFFFFFFu);
    uint32_t mlo = pci_read32(d->bus, d->slot, d->func, off);
    uint32_t mhi = 0xFFFFFFFFu;
    if (mem64) {
        pci_write32(d->bus, d->slot, d->func, (uint8_t)(off + 4), 0xFFFFFFFFu);
        mhi = pci_read32(d->bus, d->slot, d->func, (uint8_t)(off + 4));
    }
    pci_write32(d->bus, d->slot, d->func, off, lo);
    if (mem64) pci_write32(d->bus, d->slot, d->func, (uint8_t)(off + 4), hi);
    pci_write32(d->bus, d->slot, d->func, 0x04, cmd);

    uint64_t mask = ((uint64_t)mhi << 32) | (mlo & ~0xFu);
    if (mask) *size = (~mask) + 1;
    *is64 = mem64;
    return base;
}

static volatile uint8_t *map_mmio(uint64_t phys, uint64_t len) {
    if (!phys || !len) return NULL;
    uint64_t start = phys & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t end   = phys + len;
    for (uint64_t off = start; off < end; off += PAGE_SIZE)
        vmm_map((uint64_t)(uintptr_t)hhdm(off), off, PTE_WRITABLE | PTE_PCD);
    return (volatile uint8_t *)hhdm(phys);
}

static uint32_t nv_rd32(uint32_t reg) {
    return *(volatile uint32_t *)(nv_bar0 + reg);
}

#define NV_PROM_OFFSET  0x300000
#define NV_PROM_SIZE    0x40000

static int nvgpu_vbios(void) {
    uint32_t cfg50 = pci_read32(nv.bus, nv.slot, nv.func, 0x50);
    pci_write32(nv.bus, nv.slot, nv.func, 0x50, cfg50 & ~1u);

    const volatile uint8_t *rom = nv_bar0 + NV_PROM_OFFSET;
    uint8_t b0 = rom[0], b1 = rom[1];
    int ok = (b0 == 0x55 && b1 == 0xAA);
    if (!ok) {
        kprintf("[nv] VBIOS: PROM at BAR0+%x starts %02x %02x, not 55 AA -- no ROM "
                "signature. devinit cannot be written against a ROM we cannot read.\n",
                NV_PROM_OFFSET, b0, b1);
        pci_write32(nv.bus, nv.slot, nv.func, 0x50, cfg50);
        return -1;
    }
    unsigned romlen = (unsigned)rom[2] * 512;

    unsigned pcir = (unsigned)rom[0x18] | ((unsigned)rom[0x19] << 8);
    unsigned vend = 0, devid = 0; int pcir_ok = 0;
    if (pcir && pcir + 8 < NV_PROM_SIZE &&
        rom[pcir] == 'P' && rom[pcir+1] == 'C' && rom[pcir+2] == 'I' && rom[pcir+3] == 'R') {
        vend  = (unsigned)rom[pcir+4] | ((unsigned)rom[pcir+5] << 8);
        devid = (unsigned)rom[pcir+6] | ((unsigned)rom[pcir+7] << 8);
        pcir_ok = 1;
    }
    pci_write32(nv.bus, nv.slot, nv.func, 0x50, cfg50);

    kprintf("[nv] VBIOS: signature 55 AA, %u bytes, PCIR at %x\n", romlen, pcir);
    if (!pcir_ok) {
        kprintf("[nv] VBIOS: no PCIR structure where the header points -- the ROM is "
                "readable but not parseable; treat its contents as unknown.\n");
        return -1;
    }
    kprintf("[nv] VBIOS: PCIR says vendor %04x device %04x\n", vend, devid);
    if (vend != nv.vendor_id || devid != nv.device_id) {
        kprintf("[nv] VBIOS: ** THAT DOES NOT MATCH THE CARD (%04x:%04x). We are "
                "reading somebody else's ROM, or the aperture is misplaced. **\n",
                nv.vendor_id, nv.device_id);
        return -1;
    }
    kprintf("[nv] VBIOS: matches the card -- the ROM is ours, and BAR0 is coherent "
            "3 MiB deep, not just at offset 0.\n");

    romlen = NV_PROM_SIZE;
    nv_rom = (uint8_t *)kmalloc(romlen);
    if (!nv_rom) { kprintf("[nv] VBIOS: no memory for a %u-byte copy\n", romlen); return -1; }
    cfg50 = pci_read32(nv.bus, nv.slot, nv.func, 0x50);
    pci_write32(nv.bus, nv.slot, nv.func, 0x50, cfg50 & ~1u);
    {   volatile const uint32_t *r32 = (volatile const uint32_t *)rom;
        for (unsigned k = 0; k + 3 < romlen; k += 4) {
            uint32_t w = r32[k >> 2];
            nv_rom[k+0] = (uint8_t)w; nv_rom[k+1] = (uint8_t)(w >> 8);
            nv_rom[k+2] = (uint8_t)(w >> 16); nv_rom[k+3] = (uint8_t)(w >> 24);
        }
    }
    pci_write32(nv.bus, nv.slot, nv.func, 0x50, cfg50);
    nv_romlen = romlen;

    {   uint8_t *alt = (uint8_t *)kmalloc(NV_PROM_SIZE);
        if (alt) {
            if (nvgpu_vbios_pramin(alt, NV_PROM_SIZE) == 0) {
                nv_rom = alt; nv_romlen = NV_PROM_SIZE;
                kprintf("[nv] VBIOS: using the PRAMIN (VRAM) image\n");
            } else {
                kfree(alt);
                kprintf("[nv] VBIOS: falling back to the PROM image\n");
            }
        }
    }

    {   volatile const uint32_t *r32 = (volatile const uint32_t *)rom;
        unsigned ctl = 0x100 >> 2, hi = 0xece4 >> 2;
        uint32_t c1 = r32[ctl], h1 = r32[hi];
        for (volatile int d = 0; d < 100000; d++) { }
        uint32_t c2 = r32[ctl], h2 = r32[hi];
        kprintf("[nv] VBIOS: reread test -- inside image 0 @100: %08x then %08x (%s); "
                "above it @ece4: %08x then %08x (%s)\n",
                c1, c2, c1 == c2 ? "stable" : "UNSTABLE",
                h1, h2, h1 == h2 ? "stable" : "UNSTABLE -- unbacked window, not data");
    }

    {   unsigned rl = (unsigned)nv_rom[2] * 512, same = 0, n = 0;
        if (rl && rl + 256 <= nv_romlen) {
            for (unsigned k = 0; k < 256; k++, n++) if (nv_rom[k] == nv_rom[rl + k]) same++;
            kprintf("[nv] VBIOS: first 256 bytes vs the same at %x: %u/%u identical -- %s\n",
                    rl, same, n, same == n
                    ? "THE APERTURE MIRRORS. The ROM is one image; anything above it is a wrap."
                    : "not a mirror, the region above image 0 is real data.");
        }
    }

    {   unsigned img = 0, total = 0;
        for (int n = 0; n < 8 && img + 0x1a < nv_romlen; n++) {
            unsigned sig = (unsigned)nv_rom[img] | ((unsigned)nv_rom[img+1] << 8);
            if (sig != 0xAA55 && sig != 0xBB77 && sig != 0x4E56) break;
            unsigned pc = img + ((unsigned)nv_rom[img+0x18] | ((unsigned)nv_rom[img+0x19] << 8));
            if (pc + 0x16 >= nv_romlen) break;
            int ok_pcir = (nv_rom[pc]=='P'&&nv_rom[pc+1]=='C'&&nv_rom[pc+2]=='I'&&nv_rom[pc+3]=='R') ||
                          (nv_rom[pc]=='N'&&nv_rom[pc+1]=='P'&&nv_rom[pc+2]=='D'&&nv_rom[pc+3]=='S') ||
                          (nv_rom[pc]=='R'&&nv_rom[pc+1]=='G'&&nv_rom[pc+2]=='I'&&nv_rom[pc+3]=='S');
            if (!ok_pcir) break;
            unsigned ilen = ((unsigned)nv_rom[pc+0x10] | ((unsigned)nv_rom[pc+0x11] << 8)) * 512;
            unsigned ctype = nv_rom[pc+0x14], last = nv_rom[pc+0x15] & 0x80;
            if (ctype != 0x70) {
                unsigned phdr = (unsigned)nv_rom[pc+0x0a] | ((unsigned)nv_rom[pc+0x0b] << 8);
                unsigned np = (pc + phdr + 0x0f) & ~0x0fu;
                if (np + 0x0b < nv_romlen && nv_rom[np] == 'N' && nv_rom[np+1] == 'P' &&
                    nv_rom[np+2] == 'D' && nv_rom[np+3] == 'E') {
                    ilen = ((unsigned)nv_rom[np+8] | ((unsigned)nv_rom[np+9] << 8)) * 512;
                    last = nv_rom[np+0x0a] & 0x80;
                }
            }
            kprintf("[nv] VBIOS: image %d @ %x, %u bytes, code type %02x%s\n",
                    n, img, ilen, ctype, last ? " (last)" : "");
            if (n == 0) g_nv_img0 = ilen;
            else if (ctype == 0xe0 && !g_nv_imgd) g_nv_imgd = img;
            if (ctype == 0x70) last = 0x80;
            total = img + ilen;
            if (last || !ilen) break;
            img += ilen;
        }
        kprintf("[nv] VBIOS: %u bytes of images in a %u-byte window\n", total, nv_romlen);
        kprintf("[nv] VBIOS: image remap -- image0 is %u bytes, first type-0xe0 image at %x: "
                "%s\n", g_nv_img0, g_nv_imgd,
                g_nv_imgd ? "pointers past image 0 are re-based onto it, as nouveau does"
                          : "NO type-0xe0 image, so no remap (pointers are used raw)");
    }
    return 0;
}

static int nvgpu_vbios_pramin(uint8_t *dst, unsigned len) {
    if (!nv_bar0) return -1;
    uint32_t a = nv_reg_rd(0x021c04);
    if (a & 1) { kprintf("[nv] PRAMIN: display disabled (0x021c04=%x)\n", a); return -1; }
    a = nv_reg_rd(0x619f04);
    if (!(a & 8))       { kprintf("[nv] PRAMIN: window not enabled (0x619f04=%x)\n", a); return -1; }
    if ((a & 3) != 1)   { kprintf("[nv] PRAMIN: image not in VRAM (0x619f04=%x)\n", a); return -1; }
    uint64_t addr = (uint64_t)(a & 0xffffff00u) << 8;
    if (!addr) addr = ((uint64_t)nv_reg_rd(0x001700) << 16) + 0xf0000;

    uint32_t saved = nv_reg_rd(0x001700);
    *(volatile uint32_t *)(nv_bar0 + 0x001700) = (uint32_t)(addr >> 16);
    for (unsigned i = 0; i + 3 < len && i < 0x100000; i += 4) {
        uint32_t w = *(volatile uint32_t *)(nv_bar0 + 0x700000 + i);
        dst[i+0] = (uint8_t)w;       dst[i+1] = (uint8_t)(w >> 8);
        dst[i+2] = (uint8_t)(w >> 16); dst[i+3] = (uint8_t)(w >> 24);
    }
    *(volatile uint32_t *)(nv_bar0 + 0x001700) = saved;
    kprintf("[nv] PRAMIN: read %u bytes from VRAM image at %lx (window restored)\n",
            len, (unsigned long)addr);
    return (dst[0] == 0x55 && dst[1] == 0xAA) ? 0 : -1;
}

static int nvgpu_devinit_tables(unsigned bit_i_off, unsigned bit_i_len);
static int nvgpu_pmu_find(unsigned bit_p_off, unsigned bit_p_len, unsigned bit_p_ver);

static int nvgpu_bit(void) {
    if (!nv_rom) return -1;
    unsigned bit = 0;
    for (unsigned k = 0; k + 5 < nv_romlen; k++)
        if (nv_rom[k] == 0xFF && nv_rom[k+1] == 0xB8 &&
            nv_rom[k+2] == 'B' && nv_rom[k+3] == 'I' && nv_rom[k+4] == 'T') { bit = k; break; }
    if (!bit) { kprintf("[nv] BIT: no \\xff\\xb8BIT token in %u bytes of ROM\n", nv_romlen); return -1; }

    unsigned hlen = nv_rom[bit + 8], esz = nv_rom[bit + 9], nent = nv_rom[bit + 10];
    if (!esz || !nent || bit + hlen + nent * esz > nv_romlen) {
        kprintf("[nv] BIT: header at %x says hlen %u esz %u entries %u -- that does not "
                "fit in the ROM, so the layout is wrong, not the data.\n", bit, hlen, esz, nent);
        return -1;
    }

    unsigned letters = 0, init_off = 0, init_len = 0;
    unsigned pmu_off = 0, pmu_len = 0, pmu_ver = 0;
    for (unsigned e = 0; e < nent; e++) {
        const uint8_t *q = nv_rom + bit + hlen + e * esz;
        uint8_t id = q[0];
        if ((id >= 'A' && id <= 'Z') || (id >= 'a' && id <= 'z')) letters++;
        if (id == 'I') { init_len = (unsigned)q[2] | ((unsigned)q[3] << 8);
                         init_off = (unsigned)q[4] | ((unsigned)q[5] << 8); }
        if (id == 'M') { g_nv_bitM_ver = q[1];
                         g_nv_bitM_len = (unsigned)q[2] | ((unsigned)q[3] << 8);
                         g_nv_bitM_off = (unsigned)q[4] | ((unsigned)q[5] << 8); }
        if (id == 'p') { pmu_ver = q[1];
                         pmu_len = (unsigned)q[2] | ((unsigned)q[3] << 8);
                         pmu_off = (unsigned)q[4] | ((unsigned)q[5] << 8); }
    }
    kprintf("[nv] BIT at %x: %u entries of %u bytes (header %u), %u/%u ids are letters\n",
            bit, nent, esz, hlen, letters, nent);
    if (letters * 2 < nent) {
        kprintf("[nv] BIT: most ids are not letters -- this is a MISPARSE, not a ROM.\n");
        return -1;
    }
    if (!init_off) { kprintf("[nv] BIT: no 'I' entry -- no devinit scripts to run.\n"); return -1; }
    kprintf("[nv] BIT: 'I' (devinit) at %x, %u bytes -- devinit has something to execute.\n",
            init_off, init_len);
    g_nv_bit_i = init_off;
    nvgpu_devinit_tables(init_off, init_len);
    if (pmu_off) nvgpu_pmu_find(pmu_off, pmu_len, pmu_ver);
    else kprintf("[nv] pmu: no BIT 'p' entry -- no PMU applications in this ROM.\n");
    return 0;
}

static unsigned nv_A(unsigned a) {
    if (g_nv_img0 && g_nv_imgd && a >= g_nv_img0) return a - g_nv_img0 + g_nv_imgd;
    return a;
}
static uint8_t nv_rom8(unsigned off) {
    off = nv_A(off);
    return (nv_rom && off < nv_romlen) ? nv_rom[off] : 0;
}
static unsigned nv_rd16(unsigned off) {
    off = nv_A(off);
    if (!nv_rom || off + 1 >= nv_romlen) return 0;
    return (unsigned)nv_rom[off] | ((unsigned)nv_rom[off + 1] << 8);
}

static const uint8_t nv_oplen[256] = {
    [0x36]=1,[0x37]=11,[0x38]=1,[0x39]=2,[0x3a]=3,[0x3b]=2,[0x3c]=2,
    [0x47]=9,[0x48]=9,[0x4b]=9,[0x4f]=5,[0x52]=4,[0x53]=3,[0x57]=3,
    [0x59]=7,[0x5a]=7,[0x5b]=3,[0x5c]=3,[0x5e]=6,[0x5f]=22,[0x62]=5,
    [0x63]=1,[0x65]=13,[0x67]=1,[0x68]=1,[0x69]=5,[0x6b]=2,[0x6d]=3,
    [0x6e]=13,[0x6f]=2,[0x71]=1,[0x72]=1,[0x73]=9,[0x74]=3,[0x75]=2,
    [0x76]=2,[0x77]=7,[0x78]=6,[0x79]=7,[0x7a]=9,[0x8c]=1,[0x8d]=1,
    [0x8e]=1,[0x90]=9,[0x96]=17,[0x97]=13,[0x9a]=7,
};

static int nv_walk(unsigned at, int depth, uint8_t *seen, unsigned *subs, int *nsub) {
    int n = 0;
    while (at && at < nv_romlen && n < 4096) {
        uint8_t op = nv_rom[at];
        seen[op] = 1;
        if (op == 0x71) { n++; return n; }
        unsigned len = nv_oplen[op];
        if (op == 0x58 || op == 0x91) len = 6 + (unsigned)nv_rom[at + 5] * 4;
        if (op == 0x8f) {
            unsigned gcount = 0;
            if (g_nv_bitM_ver == 1 && g_nv_bitM_len >= 5) gcount = nv_rom[g_nv_bitM_off + 2];
            else if (g_nv_bitM_ver == 2 && g_nv_bitM_len >= 3) gcount = nv_rom[g_nv_bitM_off + 0];
            len = gcount ? 7 + (unsigned)nv_rom[at + 6] * gcount * 4 : 0;
        }
        if (op == 0xac) len = 13;
        if (op == 0x4d) len = 4 + (unsigned)nv_rom[at + 3] * 2;
        if (op == 0x56) len = 3;
        if (op == 0x33) len = 2;
        if (op == 0x4c) len = 4 + (unsigned)nv_rom[at + 3] * 3;
        if (op == 0xa9) len = 2 + (unsigned)nv_rom[at + 1];
        if (!len) {
            kprintf("[nv] devinit:   stopped at %x: opcode %02x has no fixed stride "
                    "(either variable-length in nouveau, or unknown to it). "
                    "Bytes around it:\n", at, op);
            unsigned from = at > 16 ? at - 16 : 0;
            for (int r = 0; r < 6; r++) {
                unsigned b = from + r * 16;
                if (b + 16 > nv_romlen) break;
                kprintf("[nv] devinit:     %05x: %02x %02x %02x %02x %02x %02x %02x %02x "
                        "%02x %02x %02x %02x %02x %02x %02x %02x%s\n", b,
                        nv_rom[b+0],nv_rom[b+1],nv_rom[b+2],nv_rom[b+3],
                        nv_rom[b+4],nv_rom[b+5],nv_rom[b+6],nv_rom[b+7],
                        nv_rom[b+8],nv_rom[b+9],nv_rom[b+10],nv_rom[b+11],
                        nv_rom[b+12],nv_rom[b+13],nv_rom[b+14],nv_rom[b+15],
                        (at >= b && at < b + 16) ? "   <-- stop is on this line" : "");
            }
            return -n;
        }
        if (op == 0x5b && depth == 0 && *nsub < 32) {
            unsigned t = nv_rd16(at + 1);
            int dup = 0;
            for (int k = 0; k < *nsub; k++) if (subs[k] == t) dup = 1;
            if (!dup) subs[(*nsub)++] = t;
        }
        at += len; n++;
    }
    return n;
}

static uint32_t nv_rom32(unsigned o) {
    o = nv_A(o);
    if (!nv_rom || o + 3 >= nv_romlen) return 0;
    return (uint32_t)nv_rom[o] | ((uint32_t)nv_rom[o+1] << 8) |
           ((uint32_t)nv_rom[o+2] << 16) | ((uint32_t)nv_rom[o+3] << 24);
}
static unsigned g_nv_reg_lowbits, g_nv_reg_flagged, g_nv_reg_oob;
static uint32_t nv_xlate(uint32_t reg) {
    if (reg & 0x3u) g_nv_reg_lowbits++;
    if (reg & 0xE0000000u) g_nv_reg_flagged++;
    reg &= ~0x00000003u;
    reg &= ~0xE0000000u;
    if (reg + 3 >= (16u << 20)) { g_nv_reg_oob++; return ~0u; }
    return reg;
}
static uint32_t nv_reg_rd(uint32_t reg) {
    reg = nv_xlate(reg);
    if (!nv_bar0 || reg == ~0u) return 0;
    return *(volatile uint32_t *)(nv_bar0 + reg);
}
static void nv_reg_wr(uint32_t reg, uint32_t val) {
    if (!g_nv_exec) return;
    reg = nv_xlate(reg);
    if (!nv_bar0 || reg == ~0u) return;
    *(volatile uint32_t *)(nv_bar0 + reg) = val;
}
static void nv_vga_wr(unsigned port, uint8_t v) {
    if (!nv_bar0 || !g_nv_exec) return;
    *(volatile uint8_t *)(nv_bar0 + 0x601000 + port) = v;
}
static uint8_t nv_vga_rd(unsigned port) {
    if (!nv_bar0) return 0;
    return *(volatile uint8_t *)(nv_bar0 + 0x601000 + port);
}

static unsigned g_nv_ctime_calls, g_nv_ctime_waited, g_nv_ctime_timeouts;
static void nv_mdelay(unsigned ms) {
    extern uint64_t timer_cycles_per_ms(void);
    uint64_t cpm = timer_cycles_per_ms();
    if (!cpm) { for (volatile unsigned long d = 0; d < 4000000ul * ms; d++) { } return; }
    uint64_t t0, t;
    __asm__ volatile("rdtsc; shl $32, %%rdx; or %%rdx, %%rax" : "=a"(t0) :: "rdx");
    do { __asm__ volatile("rdtsc; shl $32, %%rdx; or %%rdx, %%rax" : "=a"(t) :: "rdx");
    } while (t - t0 < cpm * ms);
}

static uint32_t nv_shift(uint32_t d, uint8_t sh) {
    return sh < 0x80 ? (d >> sh) : (d << (0x100 - sh));
}

static unsigned nv_cond_table;
static int nv_cond_met(uint8_t cond) {
    if (!nv_cond_table) return 0;
    unsigned e = nv_cond_table + cond * 12;
    uint32_t reg = nv_rom32(e), msk = nv_rom32(e + 4), val = nv_rom32(e + 8);
    return (nv_reg_rd(reg) & msk) == val;
}

static unsigned nv_run_body(unsigned at, int depth, int *exec, int *ops, unsigned *n);

static int nv_run(unsigned at, int depth, int *exec, int *ops) {
    while (at && at < nv_romlen && *ops < 4096) {
        uint8_t op = nv_rom[at];
        (*ops)++;
        switch (op) {
        case 0x71:
            return 0;
        case 0x72:
            *exec = 1; at += 1; break;
        case 0x75: {
            uint8_t c = nv_rom[at + 1];
            int met = nv_cond_met(c);
            if (!met) *exec = 0;
            at += 2; break; }
        case 0x5b: {
            unsigned t = nv_rd16(at + 1);
            if (depth < 4) nv_run(t, depth + 1, exec, ops);
            at += 3; break; }
        case 0x7a: {
            uint32_t reg = nv_rom32(at + 1), data = nv_rom32(at + 5);
            if (reg == 0x000200) data |= 1;
            if (*exec) nv_reg_wr(reg, data);
            at += 9; break; }
        case 0x6e: {
            uint32_t reg = nv_rom32(at + 1), mask = nv_rom32(at + 5), data = nv_rom32(at + 9);
            if (*exec) nv_reg_wr(reg, (nv_reg_rd(reg) & mask) | data);
            at += 13; break; }
        case 0x5f: {
            uint32_t sreg = nv_rom32(at + 1); uint8_t sh = nv_rom[at + 5];
            uint32_t smask = nv_rom32(at + 6), sxor = nv_rom32(at + 10);
            uint32_t dreg = nv_rom32(at + 14), dmask = nv_rom32(at + 18);
            if (*exec) {
                uint32_t d = (nv_shift(nv_reg_rd(sreg), sh) & smask) ^ sxor;
                nv_reg_wr(dreg, (nv_reg_rd(dreg) & dmask) | d);
            }
            at += 22; break; }
        case 0x38:
            *exec = !*exec; at += 1; break;
        case 0x56: {
            uint8_t c = nv_rom[at + 1], retry = nv_rom[at + 2];
            if (*exec) {
                unsigned wait = (unsigned)retry * 50u;
                if (wait > 100) wait = 100;
                int met = 0; unsigned polls = 0;
                while (wait--) {
                    polls++;
                    if (nv_cond_met(c)) { met = 1; break; }
                    nv_mdelay(20);
                }
                if (!met) *exec = 0;
                g_nv_ctime_calls++; if (polls > 1) g_nv_ctime_waited++;
                if (!met) g_nv_ctime_timeouts++;
            }
            at += 3; break; }
        case 0x90: {
            uint32_t sreg = nv_rom32(at + 1), dreg = nv_rom32(at + 5);
            if (*exec) nv_reg_wr(dreg, nv_reg_rd(sreg));
            at += 9; break; }
        case 0x8e:
            if (*exec) { if (nv_gpio_reset(0xff) < 0) g_nv_skipped_gpio++; }
            at += 1; break;
        case 0xa9:
            if (*exec) { if (nv_gpio_reset(0xff) < 0) g_nv_skipped_gpio++; }
            at += 2 + (unsigned)nv_rom[at + 1]; break;
        case 0x8c:
        case 0x8d:
            at += 1; break;
        case 0x33: {
            unsigned cnt = nv_rom[at + 1];
            unsigned body = at + 2, endp = body;
            for (unsigned k = 0; k < cnt && k < 256; k++) {
                unsigned sub_ops = 0;
                endp = nv_run_body(body, depth, exec, ops, &sub_ops);
                if (!endp) return -1;
            }
            at = endp; break; }
        case 0x36:
            return (int)at + 1;
        case 0x74: {
            unsigned us = nv_rd16(at + 1);
            if (*exec) for (volatile unsigned d = 0; d < us * 40u; d++) { }
            at += 3; break; }
        case 0x97: {
            uint32_t reg = nv_rom32(at + 1), mask = nv_rom32(at + 5), add = nv_rom32(at + 9);
            if (*exec) {
                uint32_t v = nv_reg_rd(reg);
                nv_reg_wr(reg, (v & mask) | ((v + add) & ~mask));
            }
            at += 13; break; }
        case 0x53: {
            uint8_t idx = nv_rom[at + 1], val = nv_rom[at + 2];
            if (*exec) { nv_vga_wr(0x03d4, idx); nv_vga_wr(0x03d5, val); }
            at += 3; break; }
        case 0x69: {
            unsigned port = nv_rd16(at + 1);
            uint8_t mask = nv_rom[at + 3], data = nv_rom[at + 4];
            if (*exec) {
                if (port == 0x03c3 && data == 0x01) {
                    nv_reg_wr(0x614100, (nv_reg_rd(0x614100) & ~0xf0800000u) | 0x00800000u);
                    nv_reg_wr(0x00e18c, (nv_reg_rd(0x00e18c) & ~0x00020000u) | 0x00020000u);
                    nv_reg_wr(0x614900, (nv_reg_rd(0x614900) & ~0xf0800000u) | 0x00800000u);
                    nv_reg_wr(0x000200, (nv_reg_rd(0x000200) & ~0x40000000u));
                    for (volatile unsigned d = 0; d < 400000u; d++) { }
                } else {
                    nv_vga_wr(port, (uint8_t)((nv_vga_rd(port) & mask) | data));
                }
            }
            at += 5; break; }
        case 0x4c: {
            g_nv_skipped_i2c++;
            at += 4 + (unsigned)nv_rom[at + 3] * 3; break; }
        case 0x58: {
            uint32_t base = nv_rom32(at + 1); unsigned cnt = nv_rom[at + 5];
            unsigned o = at + 6;
            for (unsigned k = 0; k < cnt; k++, o += 4, base += 4)
                if (*exec) nv_reg_wr(base, nv_rom32(o));
            at = o; break; }
        default:
            kprintf("[nv] devinit: UNIMPLEMENTED opcode %02x at %x after %d op(s) -- "
                    "stopping rather than guessing a stride\n", op, at, *ops);
            return -1;
        }
    }
    return 0;
}

static unsigned nv_run_body(unsigned at, int depth, int *exec, int *ops, unsigned *n) {
    int r = nv_run(at, depth, exec, ops);
    (void)n;
    return r > 0 ? (unsigned)r : 0;
}

static uint64_t g_nv_bar1_phys, g_nv_bar1_size;
static unsigned g_nv_vram_mib;
static uint32_t g_nv_crystal;
static uint32_t nv_clk_pll(uint32_t pll, int depth);
static uint32_t nv_clk_vco(uint32_t dsrc, int depth) {
    return nv_clk_pll((nv_reg_rd(dsrc) & 0x100) ? 0x00e820 : 0x00e800, depth + 1);
}
static uint32_t nv_clk_div(int doff, uint32_t dsrc, uint32_t dctl, int depth) {
    uint32_t ssrc = nv_reg_rd(dsrc + doff * 4), sctl = nv_reg_rd(dctl + doff * 4);
    switch (ssrc & 3) {
    case 0:  return ((ssrc & 0x30000) != 0x30000) ? g_nv_crystal : 108000;
    case 2:  return 100000;
    case 3: {
        uint32_t v = nv_clk_vco(dsrc + doff * 4, depth);
        return (sctl & 0x80000000u) ? v * 2 / ((sctl & 0x3f) + 2) : v;
    }
    default: return 0;
    }
}
static uint32_t nv_clk_pll(uint32_t pll, int depth) {
    if (depth > 4) return 0;
    uint32_t ctrl = nv_reg_rd(pll), coef = nv_reg_rd(pll + 4);
    uint32_t P = (coef >> 16) & 0x3f, N = (coef >> 8) & 0xff, M = coef & 0xff, ref;
    uint16_t fN = 0xf000;
    if (!(ctrl & 1) || !M) return 0;
    switch (pll) {
    case 0x00e800: case 0x00e820: ref = g_nv_crystal; P = 1; break;
    case 0x132000: ref = nv_clk_pll(0x132020, depth + 1); P = (coef & 0x10000000u) ? 2 : 1; break;
    case 0x132020: ref = nv_clk_div(0, 0x137320, 0x137330, depth + 1); fN = nv_reg_rd(pll + 0x10) >> 16; break;
    case 0x137000: case 0x137020: case 0x137040: case 0x1370e0:
        ref = nv_clk_div((pll & 0xff) / 0x20, 0x137120, 0x137140, depth + 1); break;
    default: return 0;
    }
    if (!P) P = 1;
    uint64_t v = (uint64_t)ref * N + (((uint64_t)(uint16_t)(fN + 4096) * ref) >> 13);
    return (uint32_t)(v / (M * P));
}
static uint32_t nv_clk_read(int idx) {
    uint32_t sctl = nv_reg_rd(0x137250 + idx * 4), sclk, sdiv;
    if (idx < 7) {
        if (nv_reg_rd(0x137100) & (1u << idx)) { sclk = nv_clk_pll(0x137000 + idx * 0x20, 0); sdiv = 1; }
        else                                    { sclk = nv_clk_div(idx, 0x137160, 0x1371d0, 0); sdiv = 0; }
    } else {
        uint32_t ssrc = nv_reg_rd(0x137160 + idx * 4);
        sclk = nv_clk_div(idx, 0x137160, 0x1371d0, 0); sdiv = 0;
        if ((ssrc & 3) == 3 && (ssrc & 0x100)) {
            if (ssrc & 0x40000000u) sclk = nv_clk_pll(0x1370e0, 0);
            sdiv = 1;
        }
    }
    if (sctl & 0x80000000u) {
        sdiv = sdiv ? ((sctl >> 8) & 0x3f) + 2 : (sctl & 0x3f) + 2;
        return sclk * 2 / sdiv;
    }
    return sclk;
}
static void nv_clk_report(const char *when) {
    uint32_t strap = nv_reg_rd(0x101000) & 0x00400040u;
    g_nv_crystal = strap == 0x00400000u ? 27000 : strap == 0x00400040u ? 25000
                 : strap == 0x00000040u ? 14318 : 13500;
    kprintf("[nv] clk %s: raw 137100=%08x 137000=%08x/%08x 137250=%08x 137120=%08x 137140=%08x 1373f4=%08x 132000=%08x/%08x 132020=%08x/%08x\n",
            when, nv_reg_rd(0x137100), nv_reg_rd(0x137000), nv_reg_rd(0x137004), nv_reg_rd(0x137250),
            nv_reg_rd(0x137120), nv_reg_rd(0x137140), nv_reg_rd(0x1373f4),
            nv_reg_rd(0x132000), nv_reg_rd(0x132004), nv_reg_rd(0x132020), nv_reg_rd(0x132024));
    uint32_t mem = 0, m = nv_reg_rd(0x1373f4) & 0xf;
    if (m == 1) mem = nv_clk_pll(0x132020, 0); else if (m == 2) mem = nv_clk_pll(0x132000, 0);
    uint32_t gpcpll = nv_reg_rd(0x137000);
    if ((gpcpll & 0xFFF00000u) == 0xBAD00000u)
        kprintf("[nv] clk %s: GPC PLL 0x137000 reads %08x -- a PRI error, so NO gpc clock is claimed. "
                "On Pascal the clock block answers only NVIDIA's signed PMU firmware, which is why "
                "nouveau has no .clk for GP108; the GPC number must come from timing real work.\n",
                when, gpcpll);
    kprintf("[nv] clk %s: crystal %u kHz | mem %u MHz  pmu %u MHz%s  (Kepler-layout decode, UNVERIFIED on Pascal; "
            "GT 1030 GDDR5 is rated 1502 MHz, core 1227 base / 1468 boost)\n",
            when, g_nv_crystal, mem / 1000, nv_clk_read(0x0c) / 1000,
            ((gpcpll & 0xFFF00000u) == 0xBAD00000u) ? "" : "  (gpc/rop decoded below)");
    if ((gpcpll & 0xFFF00000u) != 0xBAD00000u)
        kprintf("[nv] clk %s: gpc %u MHz  rop %u MHz\n", when, nv_clk_read(0) / 1000, nv_clk_read(1) / 1000);
}

#define NV_MMU_BASE   0x10000000u
#define NV_MMU_INST   (NV_MMU_BASE + 0x0000)
#define NV_MMU_PD3    (NV_MMU_BASE + 0x1000)
#define NV_MMU_PD2    (NV_MMU_BASE + 0x2000)
#define NV_MMU_PD1    (NV_MMU_BASE + 0x3000)
#define NV_MMU_PD0    (NV_MMU_BASE + 0x4000)
#define NV_MMU_PT     (NV_MMU_BASE + 0x5000)
#define NV_MMU_DATA   (NV_MMU_BASE + 0x100000)
static uint32_t g_nv_pramin_win = 0xffffffffu;
static void nv_vram_win(uint32_t a) {
    if ((a >> 16) != g_nv_pramin_win) { g_nv_pramin_win = a >> 16; nv_reg_wr(0x1700, g_nv_pramin_win); }
}
static void nv_vram_wr32(uint32_t a, uint32_t v) {
    nv_vram_win(a); *(volatile uint32_t *)(nv_bar0 + 0x700000 + (a & 0xffff)) = v;
}
static uint32_t nv_vram_rd32(uint32_t a) {
    nv_vram_win(a); return *(volatile uint32_t *)(nv_bar0 + 0x700000 + (a & 0xffff));
}
static void nv_vram_wr64(uint32_t a, uint64_t v) { nv_vram_wr32(a, (uint32_t)v); nv_vram_wr32(a + 4, (uint32_t)(v >> 32)); }
static int nv_wait(uint32_t reg, uint32_t mask, uint32_t want, unsigned ms) {
    for (unsigned t = 0; t <= ms; t++) {
        if ((nv_reg_rd(reg) & mask) == want) return 1;
        nv_mdelay(1);
    }
    return 0;
}
static volatile uint32_t *g_nv_b1;
static int nv_mmu_bar1_test(void) {
    if (!g_nv_bar1_phys || g_nv_bar1_size < (1u << 20)) { kprintf("[nv] mmu: no BAR1 aperture recorded -- skipped\n"); return 0; }
    if (g_nv_vram_mib < 512) { kprintf("[nv] mmu: VRAM not verified (%u MiB) -- skipped\n", g_nv_vram_mib); return 0; }
    uint32_t saved1700 = nv_reg_rd(0x1700);
    g_nv_pramin_win = 0xffffffffu;

    for (uint32_t a = NV_MMU_INST; a < NV_MMU_PT + 0x1000; a += 4) nv_vram_wr32(a, 0);
    for (int n = 0; n < 4; n++) {
        nv_vram_wr32(NV_MMU_DATA + n * 0x1000,       0xC0DE0000u | n);
        nv_vram_wr32(NV_MMU_DATA + n * 0x1000 + 0x40, 0x5EED0000u | n);
    }
    nv_vram_wr64(NV_MMU_PD3, (1ull << 1) | (NV_MMU_PD2 >> 4));
    nv_vram_wr64(NV_MMU_PD2, (1ull << 1) | (NV_MMU_PD1 >> 4));
    nv_vram_wr64(NV_MMU_PD1, (1ull << 1) | (NV_MMU_PD0 >> 4));
    nv_vram_wr64(NV_MMU_PD0 + 0, 0);
    nv_vram_wr64(NV_MMU_PD0 + 8, (1ull << 1) | (NV_MMU_PT >> 4));
    for (int n = 0; n < 4; n++)
        nv_vram_wr64(NV_MMU_PT + n * 8, 1ull | ((uint64_t)(NV_MMU_DATA + (3 - n) * 0x1000) >> 4));
    nv_vram_wr64(NV_MMU_INST + 0x200, (1ull << 10) | (1ull << 11) | NV_MMU_PD3);
    nv_vram_wr64(NV_MMU_INST + 0x208, g_nv_bar1_size - 1);
    uint32_t pt0 = nv_vram_rd32(NV_MMU_PT), inst200 = nv_vram_rd32(NV_MMU_INST + 0x200);
    kprintf("[nv] mmu: tables built in VRAM @%x (PT[0] reads back %08x, inst+0x200 %08x)\n",
            NV_MMU_BASE, pt0, inst200);
    nv_reg_wr(0x1700, saved1700); g_nv_pramin_win = 0xffffffffu;

    uint32_t old1704 = nv_reg_rd(0x1704);
    nv_reg_wr(0x1704, 0x80000000u | (NV_MMU_INST >> 12));
    int bound = nv_wait(0x1710, 0x3, 0, 2000);
    int slot = 0;
    for (unsigned t = 0; t <= 2000 && !(slot = !!(nv_reg_rd(0x100c80) & 0x00ff0000u)); t++) nv_mdelay(1);
    uint64_t pdb = (uint64_t)(NV_MMU_PD3 >> 12) << 4;
    nv_reg_wr(0x100cb8, (uint32_t)pdb);
    nv_reg_wr(0x100cec, (uint32_t)(pdb >> 32));
    nv_reg_wr(0x100cbc, 0x80000000u | 0x1 | 0x4);
    int inval = nv_wait(0x100c80, 0x00008000u, 0x00008000u, 2000);
    kprintf("[nv] mmu: BAR1 bound (0x1704 %08x -> %08x, 0x1710 %s), invalidate slot %s / %s\n",
            old1704, nv_reg_rd(0x1704), bound ? "idle" : "STUCK BUSY",
            slot ? "free" : "none", inval ? "queued" : "NOT ACKED");

    volatile uint32_t *b1 = (volatile uint32_t *)map_mmio(g_nv_bar1_phys, 0x20000);
    if (!b1) { kprintf("[nv] mmu: could not map BAR1\n"); return 0; }
    g_nv_b1 = b1;
    int ok_rd = 0;
    for (int n = 0; n < 4; n++) {
        uint32_t v = b1[n * 0x400], want = 0xC0DE0000u | (3 - n);
        kprintf("[nv] mmu: BAR1 page %d reads %08x (tag of VRAM page %d would be %08x) %s\n",
                n, v, 3 - n, want, v == want ? "TRANSLATED" : v == (0xC0DE0000u | n) ? "IDENTITY -- tables ignored" : "WRONG");
        ok_rd += v == want;
    }
    b1[0x10] = 0xB1A5B1A5u;
    nv_reg_wr(0x070000, 1);
    int fl = nv_wait(0x070000, 0x2, 0, 2000);
    g_nv_pramin_win = 0xffffffffu;
    uint32_t landed = nv_vram_rd32(NV_MMU_DATA + 3 * 0x1000 + 0x40);
    uint32_t other  = nv_vram_rd32(NV_MMU_DATA + 0 * 0x1000 + 0x40);
    nv_reg_wr(0x1700, saved1700); g_nv_pramin_win = 0xffffffffu;
    kprintf("[nv] mmu: write via BAR1 page 0 -> VRAM page 3 reads %08x (want b1a5b1a5), page 0 still %08x (want 5eed0000), flush %s\n",
            landed, other, fl ? "done" : "TIMED OUT");
    int pass = ok_rd == 4 && landed == 0xB1A5B1A5u && other == 0x5EED0000u;
    kprintf("[nv] mmu: %s -- %s\n", pass ? "PASS" : "FAIL",
            pass ? "the card walks OUR five-level page tables, both directions"
                 : "see the lines above for which direction broke");
    return pass;
}

static int g_nv_ce_runl = -1, g_nv_ce_reset = -1, g_nv_gr_runl = -1, g_nv_ce_pbdma = -1;
static uint32_t g_nv_npbdma;
static struct { uint32_t type; int runl, reset; } g_nv_eng[16];
static int g_nv_neng;
static void nv_top_report(void) {
    static const char *const names[] = { "GR", "CE0", "CE1", "CE2", "?", "?", "?", "?", "MSPDEC", "MSPPP",
                                         "MSVLD", "MSENC", "VIC", "SEC2", "NVENC", "NVENC1", "NVDEC", "?",
                                         "IOCTRL", "LCE", "GSP", "NVJPG" };
    uint32_t type = ~0u, inst = 0, addr = 0; int runl = -1, eng = -1, reset = -1, intr = -1, fault = -1, n = 0;
    for (int i = 0; i < 64; i++) {
        uint32_t d = nv_reg_rd(0x022700 + i * 4);
        if ((d & 0xFFF00000u) == 0xBAD00000u) { kprintf("[nv] top: entry %d reads %08x -- PRI error, table not readable\n", i, d); return; }
        switch (d & 3) {
        case 0: continue;
        case 1:
            inst = (d >> 26) & 0xf; addr = d & 0x00fff000u;
            if (d & 4) fault = (d >> 3) & 0x7f;
            break;
        case 2:
            if (d & 0x20) eng   = (d >> 26) & 0xf;
            if (d & 0x10) runl  = (d >> 21) & 0xf;
            if (d & 0x08) intr  = (d >> 15) & 0x1f;
            if (d & 0x04) reset = (d >> 9) & 0x1f;
            break;
        case 3: type = (d >> 2) & 0x1fffffff; break;
        }
        if (d & 0x80000000u) continue;
        const char *nm = type < sizeof(names) / sizeof(names[0]) ? names[type] : "?";
        kprintf("[nv] top: %s inst %u  runlist %d  engine %d  addr %06x  reset %d  intr %d  fault %d\n",
                nm, inst, runl, eng, addr, reset, intr, fault);
        if (g_nv_neng < 16) { g_nv_eng[g_nv_neng].type = type; g_nv_eng[g_nv_neng].runl = runl; g_nv_eng[g_nv_neng].reset = reset; g_nv_neng++; }
        if (type == 0) g_nv_gr_runl = runl;
        type = ~0u; inst = 0; addr = 0; runl = eng = reset = intr = fault = -1; n++;
    }
    uint32_t npb = nv_reg_rd(0x002004) & 0xff;
    g_nv_npbdma = npb;
    kprintf("[nv] top: %d engine(s); %u PBDMA(s):", n, npb);
    for (uint32_t i = 0; i < npb && i < 16; i++) kprintf(" pbdma%u->runlists %03x", i, nv_reg_rd(0x002390 + i * 4));
    for (int e = 0; e < g_nv_neng && g_nv_ce_runl < 0; e++) {
        uint32_t t = g_nv_eng[e].type;
        if ((t == 1 || t == 2 || t == 3 || t == 0x13) && g_nv_eng[e].runl >= 0 && g_nv_eng[e].runl != g_nv_gr_runl) {
            g_nv_ce_runl = g_nv_eng[e].runl; g_nv_ce_reset = g_nv_eng[e].reset;
        }
    }
    for (uint32_t i = 0; i < npb && i < 16 && g_nv_ce_runl >= 0; i++)
        if (nv_reg_rd(0x002390 + i * 4) & (1u << g_nv_ce_runl)) { g_nv_ce_pbdma = (int)i; break; }
    kprintf("\n[nv] top: GR is on runlist %d; first channel goes on runlist %d (a copy engine of its own: "
            "host-switched, no firmware), served by PBDMA %d\n", g_nv_gr_runl, g_nv_ce_runl, g_nv_ce_pbdma);
}

#define NV_CH_INST    0x10000u
#define NV_CH_USERD   0x11000u
#define NV_CH_RUNL    0x12000u
#define NV_CH_GPFIFO  0x13000u
#define NV_CH_PUSH    0x14000u
#define NV_CH_SEM     0x15000u
#define NV_CH_PAYLOAD 0xFACE1030u
static void nv_mmu_invalidate(void);
#define NV_CE_SRC   0x100000u
#define NV_CE_DST   0x180000u
#define NV_CE_PUSH  0x60000u
#define NV_CE_N     128
static void nv_ce_bandwidth(void) {
    uint32_t saved1700 = nv_reg_rd(0x1700); g_nv_pramin_win = 0xffffffffu;
    for (uint32_t va = NV_CE_SRC; va < NV_CE_DST + 0x80000; va += 0x1000)
        nv_vram_wr64(NV_MMU_PT + (va >> 12) * 8, 1ull | ((uint64_t)(NV_MMU_BASE + va) >> 4));
    for (uint32_t va = NV_CE_PUSH; va < NV_CE_PUSH + 0x2000; va += 0x1000)
        nv_vram_wr64(NV_MMU_PT + (va >> 12) * 8, 1ull | ((uint64_t)(NV_MMU_BASE + va) >> 4));
    for (uint32_t i = 0; i < 0x80000; i += 4) {
        nv_vram_wr32(NV_MMU_BASE + NV_CE_SRC + i, 0xA5000000u ^ i);
        nv_vram_wr32(NV_MMU_BASE + NV_CE_DST + i, 0x11111111u);
    }
    nv_vram_wr32(NV_MMU_BASE + NV_CH_SEM, 0xDEADDEADu);
    uint32_t w = 0, pb = NV_MMU_BASE + NV_CE_PUSH;
    #define PD(v) nv_vram_wr32(pb + 4 * w++, (v))
    PD(0x20000000u | (1u << 16) | (4u << 13) | (0x0000u >> 2)); PD(0xc0b5u);
    for (int n = 0; n < NV_CE_N; n++) {
        PD(0x20000000u | (8u << 16) | (4u << 13) | (0x0400u >> 2));
        PD(0); PD(NV_CE_SRC); PD(0); PD(NV_CE_DST);
        PD(4096); PD(4096); PD(4096); PD(0x80000u / 4096);
        PD(0x80000000u | (0x386u << 16) | (4u << 13) | (0x0300u >> 2));
    }
    PD(0x20000000u | (4u << 16) | (0u << 13) | (0x0010u >> 2));
    PD(0); PD(NV_CH_SEM); PD(0xCE0DA7A0u); PD(0x01000002u);
    #undef PD
    nv_vram_wr32(NV_MMU_BASE + NV_CH_GPFIFO + 8, NV_CE_PUSH);
    nv_vram_wr32(NV_MMU_BASE + NV_CH_GPFIFO + 12, w << 10);
    nv_reg_wr(0x1700, saved1700); g_nv_pramin_win = 0xffffffffu;
    nv_mmu_invalidate();

    extern uint64_t timer_cycles_per_ms(void);
    uint64_t cpm = timer_cycles_per_ms(), t0, t1;
    __asm__ volatile("rdtsc; shl $32, %%rdx; or %%rdx, %%rax" : "=a"(t0) :: "rdx");
    g_nv_b1[(NV_CH_USERD + 0x8c) / 4] = 2;
    nv_reg_wr(0x070000, 1);
    uint32_t sem = 0;
    for (unsigned ms = 0; ms <= 5000; ms++) {
        if ((sem = g_nv_b1[NV_CH_SEM / 4]) == 0xCE0DA7A0u) break;
        for (int k = 0; k < 20; k++) (void)nv_reg_rd(0x000000);
    }
    __asm__ volatile("rdtsc; shl $32, %%rdx; or %%rdx, %%rax" : "=a"(t1) :: "rdx");
    uint64_t us = cpm ? (t1 - t0) * 1000 / cpm : 0;
    g_nv_pramin_win = 0xffffffffu;
    unsigned bad = 0;
    for (uint32_t i = 0; i < 0x80000; i += 0x4000 - 4)
        if (nv_vram_rd32(NV_MMU_BASE + NV_CE_DST + i) != (0xA5000000u ^ i)) bad++;
    nv_reg_wr(0x1700, saved1700); g_nv_pramin_win = 0xffffffffu;
    uint64_t bytes = (uint64_t)NV_CE_N * 0x80000u;
    kprintf("[nv] ce: %u copies x 512 KiB via PASCAL_DMA_COPY_A: semaphore %08x after %lu us, %u of %u spot-checks wrong\n",
            NV_CE_N, sem, (unsigned long)us, bad, (unsigned)(0x80000u / (0x4000 - 4) + 1));
    if (sem == 0xCE0DA7A0u && !bad && us)
        kprintf("[nv] ce: %lu MiB copied in %lu us = %lu MB/s copy, %lu MB/s of DRAM traffic (read+write). "
                "At the rated 1502 MHz GDDR5 x 64-bit the card peaks near 48000 MB/s.\n",
                (unsigned long)(bytes >> 20), (unsigned long)us, (unsigned long)(bytes / us),
                (unsigned long)(2 * bytes / us));
    else
        kprintf("[nv] ce: FAIL -- %s; PBDMA %d intr0 %08x, PFIFO intr %08x\n",
                sem != 0xCE0DA7A0u ? "the copies never completed" : "the destination does not match the source",
                g_nv_ce_pbdma, nv_reg_rd(0x040108 + (g_nv_ce_pbdma > 0 ? g_nv_ce_pbdma : 0) * 0x2000), nv_reg_rd(0x002100));
}

static void nv_channel_test(void) {
    if (g_nv_ce_runl < 0 || !g_nv_b1) { kprintf("[nv] chan: no copy-engine runlist or no BAR1 -- skipped\n"); return; }
    int runl = g_nv_ce_runl;
    uint32_t saved1700 = nv_reg_rd(0x1700);
    g_nv_pramin_win = 0xffffffffu;

    uint32_t pmc0 = nv_reg_rd(0x000200), want = pmc0 | 0x100u | (g_nv_ce_reset >= 0 ? 1u << g_nv_ce_reset : 0);
    nv_reg_wr(0x000200, want);
    uint32_t pbmask = g_nv_npbdma >= 32 ? 0xffffffffu : (1u << g_nv_npbdma) - 1;
    nv_reg_wr(0x000204, pbmask);
    for (uint32_t i = 0; i < g_nv_npbdma && i < 16; i++) {
        uint32_t o = i * 0x2000;
        nv_reg_wr(0x04013c + o, nv_reg_rd(0x04013c + o) & ~0x10000100u);
        nv_reg_wr(0x040108 + o, 0xffffffffu);
        nv_reg_wr(0x040148 + o, 0xffffffffu);
        nv_reg_wr(0x04012c + o, 0x000f4240u);
    }
    nv_reg_wr(0x002a04, nv_reg_rd(0x002a04) | 0xbfffffffu);
    nv_reg_wr(0x002100, 0xffffffffu);
    kprintf("[nv] chan: PMC 0x200 %08x -> %08x, 0x204 = %08x (%u PBDMAs), CE reset bit %d, runlist %d\n",
            pmc0, nv_reg_rd(0x000200), nv_reg_rd(0x000204), g_nv_npbdma, g_nv_ce_reset, runl);

    for (uint32_t a = NV_CH_INST; a < NV_CH_SEM + 0x1000; a += 4) nv_vram_wr32(NV_MMU_BASE + a, 0);
    nv_vram_wr32(NV_MMU_BASE + NV_CH_SEM, 0xDEADDEADu);
    const uint32_t hdr = 0x20000000u | (4u << 16) | (0u << 13) | (0x0010u >> 2);
    const uint32_t push[5] = { hdr, 0, NV_CH_SEM, NV_CH_PAYLOAD, 0x01000002u };
    for (int i = 0; i < 5; i++) nv_vram_wr32(NV_MMU_BASE + NV_CH_PUSH + i * 4, push[i]);
    nv_vram_wr32(NV_MMU_BASE + NV_CH_GPFIFO + 0, NV_CH_PUSH);
    nv_vram_wr32(NV_MMU_BASE + NV_CH_GPFIFO + 4, 5u << 10);
    const uint32_t ci = NV_MMU_BASE + NV_CH_INST, userd = NV_MMU_BASE + NV_CH_USERD;
    nv_vram_wr32(ci + 0x08, userd);            nv_vram_wr32(ci + 0x0c, 0);
    nv_vram_wr32(ci + 0x10, 0x0000face);       nv_vram_wr32(ci + 0x30, 0xfffff902);
    nv_vram_wr32(ci + 0x48, NV_CH_GPFIFO);     nv_vram_wr32(ci + 0x4c, 9u << 16);
    nv_vram_wr32(ci + 0x84, 0x20400000);       nv_vram_wr32(ci + 0x94, 0x30000000 | 1u);
    nv_vram_wr32(ci + 0x9c, 0x00000100);       nv_vram_wr32(ci + 0xac, 0x0000001f);
    nv_vram_wr32(ci + 0xe4, 0);                nv_vram_wr32(ci + 0xe8, 0);
    nv_vram_wr32(ci + 0xb8, 0xf8000000);       nv_vram_wr32(ci + 0xf8, 0x10003080);
    nv_vram_wr32(ci + 0xfc, 0x10000010);
    nv_vram_wr64(ci + 0x200, (1ull << 10) | (1ull << 11) | NV_MMU_PD3);
    nv_vram_wr64(ci + 0x208, g_nv_bar1_size - 1);
    const uint32_t rl = NV_MMU_BASE + NV_CH_RUNL;
    nv_vram_wr32(rl + 0, (1u << 26) | (128u << 18) | (3u << 14) | 0x2000u | 0);
    nv_vram_wr32(rl + 4, 0);
    nv_vram_wr32(rl + 8, 0 | (0u << 14));
    nv_vram_wr32(rl + 12, ci >> 12);
    for (uint32_t va = 0x10000; va < 0x20000; va += 0x1000)
        nv_vram_wr64(NV_MMU_PT + (va >> 12) * 8, 1ull | ((uint64_t)(NV_MMU_BASE + va) >> 4));
    uint32_t chk = nv_vram_rd32(NV_MMU_BASE + NV_CH_PUSH);
    nv_reg_wr(0x1700, saved1700); g_nv_pramin_win = 0xffffffffu;

    for (unsigned t = 0; t <= 2000 && !(nv_reg_rd(0x100c80) & 0x00ff0000u); t++) nv_mdelay(1);
    uint64_t pdb = (uint64_t)(NV_MMU_PD3 >> 12) << 4;
    nv_reg_wr(0x100cb8, (uint32_t)pdb); nv_reg_wr(0x100cec, (uint32_t)(pdb >> 32));
    nv_reg_wr(0x100cbc, 0x80000000u | 0x1);
    int inval = nv_wait(0x100c80, 0x00008000u, 0x00008000u, 2000);
    uint32_t viab1 = g_nv_b1[NV_CH_PUSH / 4];
    kprintf("[nv] chan: structures built (push[0] %08x via PRAMIN, %08x via BAR1), TLB invalidate %s\n",
            chk, viab1, inval ? "queued" : "NOT ACKED");

    nv_reg_wr(0x002254, 0x10000000u | (NV_CH_USERD >> 12));
    nv_reg_wr(0x800000, 0x80000000u | (ci >> 12));
    nv_reg_wr(0x800004, nv_reg_rd(0x800004) | 0x400u);
    uint32_t blk = nv_reg_rd(0x002630);
    nv_reg_wr(0x002630, blk & ~(1u << runl));
    nv_reg_wr(0x002270, (0u << 28) | (rl >> 12));
    nv_reg_wr(0x002274, ((uint32_t)runl << 20) | 2);
    int rlok = nv_wait(0x002284 + runl * 8, 0x00100000u, 0, 2000);
    kprintf("[nv] chan: bound + enabled (0x800000 %08x, 0x800004 %08x), runlist %d committed: %s, sched block %08x -> %08x\n",
            nv_reg_rd(0x800000), nv_reg_rd(0x800004), runl, rlok ? "not pending" : "STILL PENDING",
            blk, nv_reg_rd(0x002630));

    g_nv_b1[(NV_CH_USERD + 0x8c) / 4] = 1;
    nv_reg_wr(0x070000, 1); nv_wait(0x070000, 0x2, 0, 2000);
    uint32_t sem = 0, gpget = 0; unsigned ms = 0;
    for (; ms <= 2000; ms++) {
        sem = g_nv_b1[NV_CH_SEM / 4]; gpget = g_nv_b1[(NV_CH_USERD + 0x88) / 4];
        if (sem == NV_CH_PAYLOAD && gpget == 1) break;
        nv_mdelay(1);
    }
    uint32_t pb = g_nv_ce_pbdma >= 0 ? (uint32_t)g_nv_ce_pbdma * 0x2000 : 0;
    kprintf("[nv] chan: after %u ms: semaphore %08x (want %08x), USERD GP_GET %u (want 1), "
            "chan 0x800004 %08x (status %u), PFIFO intr %08x\n",
            ms, sem, NV_CH_PAYLOAD, gpget, nv_reg_rd(0x800004), (nv_reg_rd(0x800004) >> 24) & 0xf,
            nv_reg_rd(0x002100));
    kprintf("[nv] chan: PBDMA %d: intr0 %08x  mthd-addr %08x  data %08x  chid %08x  intr1 %08x (%08x %08x)\n",
            g_nv_ce_pbdma, nv_reg_rd(0x040108 + pb), nv_reg_rd(0x0400c0 + pb), nv_reg_rd(0x0400c4 + pb),
            nv_reg_rd(0x040120 + pb), nv_reg_rd(0x040148 + pb), nv_reg_rd(0x040150 + pb), nv_reg_rd(0x040154 + pb));
    int pass = sem == NV_CH_PAYLOAD && gpget == 1;
    kprintf("[nv] chan: %s -- %s\n", pass ? "PASS" : "FAIL",
            pass ? "the GT 1030 fetched OUR GPFIFO, parsed OUR pushbuffer, and released OUR semaphore"
                 : sem == 0xDEADDEADu ? "the semaphore was never written; see the channel/intr state above"
                                      : "the semaphore holds something unexpected");
    if (pass) nv_ce_bandwidth();
    nv_reg_wr(0x800004, nv_reg_rd(0x800004) | 0x800u);
}

#define NV_FW_ROOT "/disk2/lib/firmware/nvidia/gp108/"
static const char *const nv_fw_files[] = {
    "acr/bl.bin", "acr/ucode_load.bin", "acr/unload_bl.bin", "acr/ucode_unload.bin",
    "gr/fecs_bl.bin", "gr/fecs_inst.bin", "gr/fecs_data.bin", "gr/fecs_sig.bin",
    "gr/gpccs_bl.bin", "gr/gpccs_inst.bin", "gr/gpccs_data.bin", "gr/gpccs_sig.bin",
    "gr/sw_ctx.bin", "gr/sw_nonctx.bin", "gr/sw_bundle_init.bin", "gr/sw_method_init.bin",
    "sec2/desc.bin", "sec2/image.bin", "sec2/sig.bin", "nvdec/scrubber.bin",
};
static uint8_t *nv_fw_load(const char *rel, unsigned *len) {
    char path[128]; unsigned n = 0;
    for (const char *p = NV_FW_ROOT; *p && n < sizeof(path) - 1; ) path[n++] = *p++;
    for (const char *p = rel; *p && n < sizeof(path) - 1; ) path[n++] = *p++;
    path[n] = 0;
    struct statx st;
    if (vfs_stat(path, &st) != 0) { kprintf("[nv] fw: %s: NOT FOUND\n", path); return NULL; }
    unsigned long sz = st.stx_size;
    uint8_t *b = kmalloc(sz ? sz : 1);
    if (!b) { kprintf("[nv] fw: %s: no memory for %lu bytes\n", path, sz); return NULL; }
    long got = vfs_read(path, b, sz);
    if (got < 0 || (unsigned long)got != sz) {
        kprintf("[nv] fw: %s: read %ld of %lu bytes -- refused\n", path, got, sz);
        kfree(b); return NULL;
    }
    *len = (unsigned)sz;
    return b;
}
#define SEC2_BASE       0x087000u
#define SEC2_PMC_BIT    14
#define NV_ACR_INST     0x20000u
#define NV_ACR_HS_VA    0x40000u
#define NV_WPR_BASE     0x20000000u
enum { LSF_FECS = 2, LSF_GPCCS = 3, LSF_SEC2 = 7 };
struct nv_lsfw {
    int id; uint32_t flags; int sec2;
    uint8_t *img; uint32_t img_size; uint8_t *sig; uint32_t sig_size;
    uint32_t bl_size, bl_imem_off, app_start, app_size, app_entry;
    uint32_t rc_off, rc_size, rd_off, rd_size, ucode_size, data_size;
    uint32_t off_lsb, off_img, off_bld;
};
static uint32_t le32(const uint8_t *b) { return (uint32_t)b[0] | (uint32_t)b[1] << 8 | (uint32_t)b[2] << 16 | (uint32_t)b[3] << 24; }
static void put32(uint8_t *b, uint32_t v) { b[0] = v; b[1] = v >> 8; b[2] = v >> 16; b[3] = v >> 24; }
#define ALN(x, a) (((x) + (a) - 1) & ~((uint32_t)(a) - 1))
static uint32_t fl_rd(uint32_t o) { return nv_reg_rd(SEC2_BASE + o); }
static void fl_wr(uint32_t o, uint32_t v) { nv_reg_wr(SEC2_BASE + o, v); }
static void fl_mask(uint32_t o, uint32_t m, uint32_t v) { fl_wr(o, (fl_rd(o) & ~m) | v); }

static void nv_vram_write(uint32_t a, const uint8_t *b, uint32_t len) {
    for (uint32_t i = 0; i < len; i += 4) {
        uint32_t w = 0;
        for (uint32_t k = 0; k < 4 && i + k < len; k++) w |= (uint32_t)b[i + k] << (8 * k);
        nv_vram_wr32(a + i, w);
    }
}
static void nv_mmu_invalidate(void) {
    for (unsigned t = 0; t <= 2000 && !(nv_reg_rd(0x100c80) & 0x00ff0000u); t++) nv_mdelay(1);
    uint64_t pdb = (uint64_t)(NV_MMU_PD3 >> 12) << 4;
    nv_reg_wr(0x100cb8, (uint32_t)pdb); nv_reg_wr(0x100cec, (uint32_t)(pdb >> 32));
    nv_reg_wr(0x100cbc, 0x80000000u | 0x1);
    nv_wait(0x100c80, 0x00008000u, 0x00008000u, 2000);
}
static int fl_scrub(void) {
    for (unsigned t = 0; t <= 10; t++) { if (!(fl_rd(0x10c) & 6)) return 1; nv_mdelay(1); }
    return 0;
}
static int fl_reset_eng(void) {
    fl_mask(0x3c0, 1, 1); nv_mdelay(1); fl_mask(0x3c0, 1, 0);
    return fl_scrub();
}
static int fl_enable(void) {
    int ok = fl_reset_eng();
    nv_reg_wr(0x000200, nv_reg_rd(0x000200) | (1u << SEC2_PMC_BIT)); (void)nv_reg_rd(0x000200);
    ok &= fl_scrub();
    fl_wr(0x084, nv_reg_rd(0x000000));
    return ok;
}
static int fl_disable(void) {
    fl_mask(0x048, 3, 0);
    fl_wr(0x014, 0xffffffffu);
    nv_reg_wr(0x000200, nv_reg_rd(0x000200) & ~(1u << SEC2_PMC_BIT)); (void)nv_reg_rd(0x000200);
    return fl_reset_eng();
}
static void fl_imem_wr(uint32_t dst, const uint8_t *b, uint32_t len, uint32_t tag, int sec) {
    fl_wr(0x180, (sec ? 1u << 28 : 0) | 1u << 24 | dst);
    for (uint32_t i = 0; i < len; i += 256, tag++) {
        fl_wr(0x188, tag);
        for (uint32_t k = 0; k < 256; k += 4) fl_wr(0x184, i + k + 3 < len ? le32(b + i + k) : 0);
    }
}
static void fl_dmem_wr(uint32_t dst, const uint8_t *b, uint32_t len) {
    fl_wr(0x1c0, 1u << 24 | dst);
    for (uint32_t i = 0; i < len; i += 4) fl_wr(0x1c4, le32(b + i));
}

static const char *nv_cat(char *n, const char *a, const char *b) {
    unsigned i = 0;
    while (*a && i < 47) n[i++] = *a++;
    while (*b && i < 47) n[i++] = *b++;
    n[i] = 0;
    return n;
}
static int nv_lsfw_gr(struct nv_lsfw *l, int id, const char *pfx) {
    char n[48]; unsigned bl_len, in_len, da_len, sg_len;
    uint8_t *bl = nv_fw_load(nv_cat(n, pfx, "bl.bin"), &bl_len);
    uint8_t *in = nv_fw_load(nv_cat(n, pfx, "inst.bin"), &in_len);
    uint8_t *da = nv_fw_load(nv_cat(n, pfx, "data.bin"), &da_len);
    uint8_t *sg = nv_fw_load(nv_cat(n, pfx, "sig.bin"), &sg_len);
    if (!bl || !in || !da || !sg || bl_len < 24) return 0;
    uint32_t hoff = le32(bl + 12), doff = le32(bl + 16);
    if (hoff + 24 > bl_len || doff > bl_len) return 0;
    uint32_t start_tag = le32(bl + hoff + 0), code_size = le32(bl + hoff + 12);
    l->id = id; l->sec2 = 0; l->flags = id == LSF_GPCCS ? 0x8 : 0;
    l->sig = sg; l->sig_size = sg_len;
    l->bl_size = ALN(code_size, 256); l->bl_imem_off = start_tag << 8;
    l->app_start = l->bl_size; l->app_entry = 0;
    l->rc_off = 0; l->rc_size = ALN(in_len, 256);
    l->rd_off = l->rc_size; l->rd_size = ALN(da_len, 256);
    l->app_size = l->rc_size + l->rd_size;
    l->img_size = l->bl_size + l->app_size;
    l->img = kmalloc(l->img_size);
    if (!l->img) return 0;
    for (uint32_t i = 0; i < l->img_size; i++) l->img[i] = 0;
    for (uint32_t i = 0; i < l->bl_size && doff + i < bl_len; i++) l->img[i] = bl[doff + i];
    for (uint32_t i = 0; i < in_len; i++) l->img[l->app_start + l->rc_off + i] = in[i];
    for (uint32_t i = 0; i < da_len; i++) l->img[l->app_start + l->rd_off + i] = da[i];
    l->ucode_size = ALN(l->rd_off, 256) + l->bl_size;
    l->data_size = l->app_size + l->bl_size - l->ucode_size;
    kfree(bl); kfree(in); kfree(da);
    return 1;
}
static int nv_lsfw_sec2(struct nv_lsfw *l) {
    unsigned sg_len, im_len, de_len;
    uint8_t *sg = nv_fw_load("sec2/sig.bin", &sg_len), *im = nv_fw_load("sec2/image.bin", &im_len);
    uint8_t *de = nv_fw_load("sec2/desc.bin", &de_len);
    if (!sg || !im || !de || de_len < 132) return 0;
    l->id = LSF_SEC2; l->sec2 = 1; l->flags = 0;
    l->sig = sg; l->sig_size = sg_len; l->img = im; l->img_size = im_len;
    l->bl_size = ALN(le32(de + 84), 256); l->bl_imem_off = le32(de + 88);
    l->app_size = ALN(le32(de + 100), 256); l->app_start = le32(de + 96);
    l->app_entry = le32(de + 108);
    l->rc_off = le32(de + 116); l->rc_size = le32(de + 120);
    l->rd_off = le32(de + 124); l->rd_size = le32(de + 128);
    l->ucode_size = ALN(l->rd_off, 256) + l->bl_size;
    l->data_size = l->app_size + l->bl_size - l->ucode_size;
    kfree(de);
    return 1;
}

static int nv_acr_run(void) {
    static struct nv_lsfw ls[3];
    if (!nv_lsfw_gr(&ls[0], LSF_FECS, "gr/fecs_") || !nv_lsfw_gr(&ls[1], LSF_GPCCS, "gr/gpccs_") || !nv_lsfw_sec2(&ls[2])) {
        kprintf("[nv] acr: could not assemble the LS firmware -- stopped\n"); return 0;
    }
    for (int i = 0; i < 3; i++)
        if (ls[i].sig_size != 192) { kprintf("[nv] acr: falcon %d signature is %u bytes, not lsf_signature_v1's 192 -- stopped\n", ls[i].id, ls[i].sig_size); return 0; }

    uint32_t w = ALN(11 * 24, 256) + 0x100;
    for (int i = 0; i < 3; i++) {
        w = ALN(w, 256);  ls[i].off_lsb = w; w += 240;
        w = ALN(w, 4096); ls[i].off_img = w; w += ls[i].img_size;
        w = ALN(w, 256);  ls[i].off_bld = w; w += 256;
        kprintf("[nv] acr: LSF %d: lsb %05x img %05x (%u B: bl %u app %u ucode %u data %u) bld %05x\n",
                ls[i].id, ls[i].off_lsb, ls[i].off_img, ls[i].img_size, ls[i].bl_size, ls[i].app_size,
                ls[i].ucode_size, ls[i].data_size, ls[i].off_bld);
    }
    uint32_t half = ALN(w, 0x40000);
    uint32_t shadow = NV_WPR_BASE, wpr_start = shadow + half, wpr_end = wpr_start + half;
    kprintf("[nv] acr: WPR image %u bytes; shadow %08x, WPR %08x-%08x\n", w, shadow, wpr_start, wpr_end);

    uint32_t saved1700 = nv_reg_rd(0x1700); g_nv_pramin_win = 0xffffffffu;
    for (uint32_t a = 0; a < w; a += 4) nv_vram_wr32(shadow + a, 0);
    for (int i = 0; i < 3; i++) {
        struct nv_lsfw *l = &ls[i];
        uint8_t hdr[24];
        put32(hdr + 0, l->id); put32(hdr + 4, l->off_lsb); put32(hdr + 8, LSF_SEC2);
        put32(hdr + 12, l->id != LSF_SEC2); put32(hdr + 16, le32(l->sig + 80)); put32(hdr + 20, 1);
        nv_vram_write(shadow + i * 24, hdr, 24);
        uint8_t lsb[240];
        for (int k = 0; k < 192; k++) lsb[k] = l->sig[k];
        uint32_t t[12] = { l->off_img, l->ucode_size, l->data_size, l->bl_size, l->bl_imem_off, l->off_bld, 256,
                           l->app_start + l->rc_off, l->rc_size, l->app_start + l->rd_off, l->rd_size, l->flags };
        for (int k = 0; k < 12; k++) put32(lsb + 192 + k * 4, t[k]);
        nv_vram_write(shadow + l->off_lsb, lsb, 240);
        nv_vram_write(shadow + l->off_img, l->img, l->img_size);
        uint8_t bd[84];
        for (int k = 0; k < 84; k++) bd[k] = 0;
        uint64_t code = (uint64_t)wpr_start + l->off_img + l->app_start + (l->sec2 ? 0 : l->rc_off);
        uint64_t data = (uint64_t)wpr_start + l->off_img + l->app_start + l->rd_off;
        put32(bd + 32, l->sec2 ? 6 : 0);
        put32(bd + 36, (uint32_t)code); put32(bd + 40, (uint32_t)(code >> 32));
        put32(bd + 44, l->rc_off); put32(bd + 48, l->rc_size); put32(bd + 60, l->app_entry);
        put32(bd + 64, (uint32_t)data); put32(bd + 68, (uint32_t)(data >> 32)); put32(bd + 72, l->rd_size);
        if (l->sec2) { put32(bd + 76, 1); put32(bd + 80, 0x01000000u); }
        nv_vram_write(shadow + l->off_bld, bd, 84);
    }
    nv_vram_wr32(shadow + 3 * 24, 0xffffffffu);
    uint32_t chk = nv_vram_rd32(shadow + 0), chk2 = nv_vram_rd32(shadow + ls[2].off_img);

    unsigned hl, bll; uint8_t *hs = nv_fw_load("acr/ucode_load.bin", &hl), *blb = nv_fw_load("acr/bl.bin", &bll);
    if (!hs || !blb || le32(hs) != 0x10de || le32(blb) != 0x10de) { kprintf("[nv] acr: HS images missing or not 0x10de -- stopped\n"); goto out; }
    uint32_t hh = le32(hs + 12), hdoff = le32(hs + 16), hdsz = le32(hs + 20);
    uint32_t sig_dbg_off = le32(hs + hh + 0), sig_prod_off = le32(hs + hh + 8), sig_prod_sz = le32(hs + hh + 12);
    uint32_t loc = le32(hs + le32(hs + hh + 16)), sgo = le32(hs + le32(hs + hh + 20)), lh = le32(hs + hh + 24);
    uint32_t nsc_off = le32(hs + lh + 0), nsc_sz = le32(hs + lh + 4), dbase = le32(hs + lh + 8), dsz = le32(hs + lh + 12);
    uint32_t napps = le32(hs + lh + 16), app0 = le32(hs + lh + 20), app0sz = le32(hs + lh + 20 + 4 * napps);
    uint8_t *img = hs + hdoff;
    kprintf("[nv] acr: HS image %u B; non-sec %x+%x, sec %x+%x, data %x+%x, sig %u B patched at %x\n",
            hdsz, nsc_off, nsc_sz, app0, app0sz, dbase, dsz, sig_prod_sz, loc);
    uint32_t bhoff = le32(blb + 12), bdoff = le32(blb + 16);
    uint32_t b_tag = le32(blb + bhoff + 0), b_code_off = le32(blb + bhoff + 8), b_code_sz = le32(blb + bhoff + 12);

    fl_enable();
    int dbg = !!(fl_rd(0x408) & 0x00100000u);
    const uint8_t *sgsrc = hs + (dbg ? sig_dbg_off : sig_prod_off) + sgo;
    for (uint32_t k = 0; k < sig_prod_sz; k++) img[loc + k] = sgsrc[k];
    fl_disable(); int en = fl_enable();
    uint8_t *d = img + dbase;
    int pass = 0;
    put32(d + 0x210, 1); put32(d + 0x21c, 2);
    put32(d + 0x220, wpr_start >> 8); put32(d + 0x224, wpr_end >> 8); put32(d + 0x228, 1);
    put32(d + 0x22c, 0xf); put32(d + 0x230, 0xc); put32(d + 0x234, 0x2); put32(d + 0x238, shadow >> 8);
    nv_vram_write(NV_MMU_BASE + NV_ACR_HS_VA, img, hdsz);
    for (uint32_t va = NV_ACR_HS_VA; va < NV_ACR_HS_VA + ALN(hdsz, 4096); va += 0x1000)
        nv_vram_wr64(NV_MMU_PT + (va >> 12) * 8, 1ull | ((uint64_t)(NV_MMU_BASE + va) >> 4));
    for (uint32_t a = 0; a < 0x1000; a += 4) nv_vram_wr32(NV_MMU_BASE + NV_ACR_INST + a, 0);
    nv_vram_wr64(NV_MMU_BASE + NV_ACR_INST + 0x200, (1ull << 10) | (1ull << 11) | NV_MMU_PD3);
    nv_vram_wr64(NV_MMU_BASE + NV_ACR_INST + 0x208, g_nv_bar1_size - 1);
    nv_reg_wr(0x1700, saved1700); g_nv_pramin_win = 0xffffffffu;
    nv_mmu_invalidate();
    kprintf("[nv] acr: debug fuse %s -> %s signature; falcon %s; WPR shadow reads back %08x / SEC2 img %08x\n",
            dbg ? "SET" : "clear", dbg ? "DEBUG" : "PRODUCTION", en ? "enabled" : "ENABLE TIMED OUT", chk, chk2);

    fl_mask(0x048, 1, 1);
    fl_mask(0x604, 7, 0);
    fl_wr(0x054, (1u << 30) | (0u << 28) | ((NV_MMU_BASE + NV_ACR_INST) >> 12));
    fl_mask(0x090, 0x10000, 0x10000);
    fl_mask(0x0a4, 0x8, 0x8);
    int b5 = 0, b0 = 0;
    for (unsigned t = 0; t <= 10 && !b5; t++) { b5 = (fl_rd(0x008) & 8) && ((fl_rd(0x0dc) >> 12) & 7) == 5; if (!b5) nv_mdelay(1); }
    fl_mask(0x004, 8, 8); fl_mask(0x058, 2, 2);
    for (unsigned t = 0; t <= 10 && !b0; t++) { b0 = ((fl_rd(0x0dc) >> 12) & 7) == 0; if (!b0) nv_mdelay(1); }
    uint32_t imem = (fl_rd(0x108) & 0x1ff) << 8, boot_addr = b_tag << 8;
    fl_imem_wr(imem - b_code_sz, blb + bdoff + b_code_off, b_code_sz, b_tag, 0);
    uint8_t bd[84];
    for (int k = 0; k < 84; k++) bd[k] = 0;
    uint64_t cb = NV_ACR_HS_VA, db = (uint64_t)NV_ACR_HS_VA + dbase;
    put32(bd + 32, 1);
    put32(bd + 36, (uint32_t)cb); put32(bd + 40, (uint32_t)(cb >> 32));
    put32(bd + 44, nsc_off); put32(bd + 48, nsc_sz);
    put32(bd + 52, ALN(app0, 0x100)); put32(bd + 56, app0sz);
    put32(bd + 64, (uint32_t)db); put32(bd + 68, (uint32_t)(db >> 32)); put32(bd + 72, dsz);
    fl_dmem_wr(0, bd, 84);
    kprintf("[nv] acr: SEC2 bound to our VMM (%s, %s), IMEM %u B, bootloader %u B at %x tag %x\n",
            b5 ? "bind 5" : "BIND NOT 5", b0 ? "idle" : "BIND NOT IDLE", imem, b_code_sz, imem - b_code_sz, b_tag);

    fl_wr(0x040, 0xcafebeefu);
    fl_wr(0x104, boot_addr);
    fl_wr(0x100, 2);
    unsigned ms = 0; int halted = 0;
    for (; ms <= 2000 && !(halted = !!(fl_rd(0x100) & 0x10)); ms++) nv_mdelay(1);
    uint32_t mb0 = fl_rd(0x040), mb1 = fl_rd(0x044);
    fl_mask(0x004, 0xffffffffu, 0x10);
    nv_reg_wr(0x100cd4, 2); uint64_t ws = (uint64_t)(nv_reg_rd(0x100cd4) & 0xffffff00u) << 8;
    nv_reg_wr(0x100cd4, 3); uint64_t wl = ((uint64_t)(nv_reg_rd(0x100cd4) & 0xffffff00u) << 8) + 0x20000;
    kprintf("[nv] acr: HS ACR %s after %u ms: mbox0 %08x (want 0) mbox1 %08x; memory controller WPR %lx-%lx (ours %x-%x)\n",
            halted ? "HALTED" : "DID NOT HALT", ms, mb0, mb1, (unsigned long)ws, (unsigned long)wl, wpr_start, wpr_end);
    pass = halted && mb0 == 0 && ws == wpr_start && wl == wpr_end;
    kprintf("[nv] acr: %s -- %s\n", pass ? "PASS" : "FAIL",
            pass ? "NVIDIA's signed ACR ran on SEC2 and locked OUR WPR" :
            mb0 == 0xcafebeefu ? "the ACR never wrote its mailbox (did not start, or trapped early)"
                               : "see mbox0 -- the ACR's own error code");
    nv_reg_wr(0x1700, saved1700); g_nv_pramin_win = 0xffffffffu;
    return pass;
out:
    nv_reg_wr(0x1700, saved1700); g_nv_pramin_win = 0xffffffffu;
    return 0;
}

static void sec2_emem_rd(uint32_t a, uint8_t *dst, uint32_t len) {
    int em = a >= 0x01000000u;
    fl_wr(em ? 0xac0 : 0x1c0, (1u << 25) | (em ? a - 0x01000000u : a));
    for (uint32_t i = 0; i < len; i += 4) put32(dst + i, fl_rd(em ? 0xac4 : 0x1c4));
}
static void sec2_emem_wr(uint32_t a, const uint8_t *src, uint32_t len) {
    int em = a >= 0x01000000u;
    fl_wr(em ? 0xac0 : 0x1c0, (1u << 24) | (em ? a - 0x01000000u : a));
    for (uint32_t i = 0; i < len; i += 4) fl_wr(em ? 0xac4 : 0x1c4, le32(src + i));
}
static uint32_t g_cq_head, g_cq_tail, g_cq_off, g_cq_size, g_mq_head, g_mq_tail, g_mq_off;
static uint32_t sec2_msg(uint8_t *m, unsigned ms) {
    uint32_t pos = fl_rd(g_mq_tail), head;
    for (unsigned t = 0; t <= ms; t++) { head = fl_rd(g_mq_head); if (head != pos) break; nv_mdelay(1); }
    if (head == pos) return 0;
    if (head < pos) pos = g_mq_off;
    sec2_emem_rd(pos, m, 4);
    uint32_t sz = m[1];
    if (sz < 4 || sz > 128) { kprintf("[nv] sec2: message of %u bytes -- refused\n", sz); return 0; }
    if (sz > 4) sec2_emem_rd(pos + 4, m + 4, ALN(sz - 4, 4));
    fl_wr(g_mq_tail, pos + ALN(sz, 4));
    return sz;
}
static int sec2_bootstrap(int id, uint8_t seq) {
    uint8_t c[16] = { 0x08, 16, 0x3, seq, 0 };
    put32(c + 8, 0);
    put32(c + 12, (uint32_t)id);
    uint32_t pos = fl_rd(g_cq_head);
    if (pos + 16 + 4 > g_cq_off + g_cq_size) { kprintf("[nv] sec2: cmdq would need a rewind -- not implemented\n"); return 0; }
    sec2_emem_wr(pos, c, 16);
    fl_wr(g_cq_head, pos + 16);
    uint8_t m[128];
    uint32_t sz = sec2_msg(m, 1000);
    if (!sz) { kprintf("[nv] sec2: BOOTSTRAP_FALCON %d: no reply in 1000 ms\n", id); return 0; }
    uint32_t err = sz >= 12 ? le32(m + 8) : ~0u, fid = sz >= 16 ? le32(m + 12) : ~0u;
    kprintf("[nv] sec2: BOOTSTRAP_FALCON %s -> reply unit %02x seq %u (sent %u), error %08x, falcon %u\n",
            id == LSF_FECS ? "FECS" : "GPCCS", m[0], m[3], seq, err, fid);
    return m[0] == 0x08 && m[3] == seq && err == 0 && fid == (uint32_t)id;
}
static void fl_start(uint32_t base) {
    if (nv_reg_rd(base + 0x100) & (1u << 6)) nv_reg_wr(base + 0x130, 2);
    else nv_reg_wr(base + 0x100, 2);
}
static void nv_rtos_and_gr_falcons(void) {
    fl_wr(0x014, 0xffffffffu);
    fl_start(SEC2_BASE);
    g_mq_head = 0xa30; g_mq_tail = 0xa34;
    unsigned ms = 0;
    for (; ms <= 2000 && !(fl_rd(0x008) & 0x40); ms++) nv_mdelay(1);
    uint32_t pos = fl_rd(0xa34), head = fl_rd(0xa30);
    fl_wr(0x004, 0x40);
    if (head == pos) {
        kprintf("[nv] sec2: RTOS sent no init message in 2000 ms (cpuctl %08x mbox %08x/%08x irqstat %08x)\n",
                fl_rd(0x100), fl_rd(0x040), fl_rd(0x044), fl_rd(0x008));
        return;
    }
    uint8_t im[32];
    sec2_emem_rd(pos, im, 32);
    kprintf("[nv] sec2: msgq tail %08x head %08x (%s); bytes:", pos, head, pos >= 0x01000000u ? "EMEM" : "DMEM");
    for (int k = 0; k < 32; k += 4) kprintf(" %08x", le32(im + k));
    kprintf("\n");
    fl_wr(0xa34, pos + 32);
    kprintf("[nv] sec2: RTOS up after %u ms: init msg unit %02x size %u type %u, %u queues\n",
            ms, im[0], im[1], im[4], im[5]);
    if (im[0] != 0x01 || im[4] != 0x00 || im[1] != 32) { kprintf("[nv] sec2: not the gp102 init message -- stopped\n"); return; }
    for (int q = 0; q < 2; q++) {
        const uint8_t *qi = im + 8 + q * 8;
        uint32_t off = le32(qi), sz = (uint32_t)qi[4] | (uint32_t)qi[5] << 8, idx = qi[6], qid = qi[7];
        kprintf("[nv] sec2:   %s: index %u, EMEM %08x, %u bytes\n", qid ? "msgq" : "cmdq", idx, off, sz);
        if (qid == 0) { g_cq_head = 0xa00 + idx * 8; g_cq_tail = 0xa04 + idx * 8; g_cq_off = off; g_cq_size = sz; }
        else          { g_mq_head = 0xa30 + idx * 8; g_mq_tail = 0xa34 + idx * 8; g_mq_off = off; }
    }
    uint32_t pmc = nv_reg_rd(0x000200);
    nv_reg_wr(0x000200, pmc | (1u << 12)); (void)nv_reg_rd(0x000200);
    kprintf("[nv] gr: PMC 0x200 %08x -> %08x (GR enabled)\n", pmc, nv_reg_rd(0x000200));
    int f = sec2_bootstrap(LSF_FECS, 1), g = sec2_bootstrap(LSF_GPCCS, 2);
    if (!f || !g) { kprintf("[nv] gr: SEC2 did not bootstrap both falcons -- stopped\n"); return; }
    nv_reg_wr(0x409800, 0); nv_reg_wr(0x41a10c, 0); nv_reg_wr(0x40910c, 0);
    fl_start(0x41a000);
    fl_start(0x409000);
    for (ms = 0; ms <= 2000 && !(nv_reg_rd(0x409800) & 1); ms++) nv_mdelay(1);
    uint32_t r = nv_reg_rd(0x409800);
    kprintf("[nv] gr: FECS 0x409800 = %08x after %u ms (FECS cpuctl %08x, GPCCS cpuctl %08x)\n",
            r, ms, nv_reg_rd(0x409100), nv_reg_rd(0x41a100));
    if (!(r & 1)) { kprintf("[nv] gr: FAIL -- FECS never signalled ready\n"); return; }
    nv_reg_wr(0x409800, 0); nv_reg_wr(0x409500, 0x7fffffff); nv_reg_wr(0x409504, 0x21);
    nv_mdelay(1);
    nv_reg_wr(0x409800, 0); nv_reg_wr(0x409500, 0); nv_reg_wr(0x409504, 0x10);
    uint32_t size = 0;
    for (ms = 0; ms <= 2000 && !(size = nv_reg_rd(0x409800)); ms++) nv_mdelay(1);
    kprintf("[nv] gr: FECS answers method 0x10 (context image size): %u bytes after %u ms\n", size, ms);
    kprintf("[nv] gr: %s -- %s\n", size ? "PASS" : "FAIL",
            size ? "FECS and GPCCS run NVIDIA's signed firmware and FECS answers our methods"
                 : "FECS is up but did not answer method 0x10");
}

static void nvgpu_late_task(void) {
    struct statx st; unsigned waited = 0;
    while (vfs_stat(NV_FW_ROOT "acr/bl.bin", &st) != 0 && waited < 120000) { task_sleep_ms(100); waited += 100; }
    if (waited >= 120000) { kprintf("[nv] fw: the root filesystem never offered " NV_FW_ROOT " -- step 5 cannot start\n"); task_exit(); }
    unsigned ok = 0, total = 0;
    for (unsigned i = 0; i < sizeof(nv_fw_files) / sizeof(nv_fw_files[0]); i++) {
        unsigned len = 0; uint8_t *b = nv_fw_load(nv_fw_files[i], &len);
        if (!b) continue;
        uint32_t w0 = len >= 4 ? (uint32_t)b[0] | (uint32_t)b[1] << 8 | (uint32_t)b[2] << 16 | (uint32_t)b[3] << 24 : 0;
        kprintf("[nv] fw: %s %u bytes, word0 %08x\n", nv_fw_files[i], len, w0);
        ok++; total += len; kfree(b);
    }
    kprintf("[nv] fw: %u of %u gp108 firmware files read from the root filesystem (%u bytes) after %u ms\n",
            ok, (unsigned)(sizeof(nv_fw_files) / sizeof(nv_fw_files[0])), total, waited);
    if (ok == sizeof(nv_fw_files) / sizeof(nv_fw_files[0]) && nv_acr_run()) nv_rtos_and_gr_falcons();
    task_exit();
}

static void nv_vram_probe_gp102(const char *when) {
    uint32_t d = nv_reg_rd(0x100ce0);
    if ((d & 0xFFF00000u) == 0xBAD00000u) {
        kprintf("[nv] %s: 0x100ce0 reads %08x -- PRI error, FB not up\n", when, d);
        return;
    }
    uint32_t lmag = (d >> 4) & 0x3f, lsca = d & 0xf;
    uint64_t bytes = (uint64_t)lmag << (lsca + 20);
    if (d & 0x40000000u) bytes = bytes / 16 * 15;
    uint64_t mib = bytes >> 20;
    g_nv_vram_mib = (unsigned)mib;
    kprintf("[nv] %s: 0x100ce0 = %08x -> VRAM %lu MiB -- %s\n", when, d, (unsigned long)mib,
            mib == 2048 ? "MATCHES nouveau's 2048 MiB: memory is initialised"
          : mib == 0    ? "zero: memory not initialised"
                        : "does NOT match nouveau's 2048 MiB");
}

static void nv_vram_probe(const char *when) {
    unsigned chip = (nv_boot0 >> 20) & 0x1ff;
    if (chip >= 0x132 && chip <= 0x13f) { nv_vram_probe_gp102(when); return; }
    uint32_t fbps = nv_reg_rd(0x022438), fbpat = nv_reg_rd(0x02243c);
    uint32_t fbpao = nv_reg_rd(0x022554);
    unsigned per = (fbps && fbpat >= fbps && fbpat < 64) ? fbpat / fbps : 1;
    kprintf("[nv] %s: %u FBP(s), %u FBPA(s) total -> %u per FBP, disabled mask %08x\n",
            when, fbps, fbpat, per, fbpao);
    uint64_t total = 0; unsigned live = 0;
    for (unsigned fbp = 0; fbp < fbps && fbp < 8; fbp++)
    for (unsigned k = 0; k < per; k++) {
        unsigned f = fbp * per + k;
        if (fbpao & (1u << f)) continue;
        uint32_t mib = nv_reg_rd(0x11020c + f * 0x1000);
        if ((mib & 0xFFF00000u) == 0xBAD00000u) {
            kprintf("[nv] %s: FBP %u size register reads %08x -- PRI error, FB not up\n",
                    when, f, mib);
            return;
        }
        total += mib; live++;
    }
    kprintf("[nv] %s: VRAM %lu MiB across %u live FBPA(s) -- %s\n", when,
            (unsigned long)total, live,
            total == 2048 ? "MATCHES nouveau's 2048 MiB: memory is initialised"
          : total == 0    ? "zero: memory not initialised"
                          : "does NOT match nouveau's 2048 MiB");
}

static void nv_mask(uint32_t reg, uint32_t m, uint32_t v) {
    nv_reg_wr(reg, (nv_reg_rd(reg) & ~m) | v);
}
static unsigned g_nv_gpio_driven;

static int nv_gpio_reset(uint8_t match) {
    unsigned dcb = nv_rd16(0x36);
    if (!dcb || dcb + 8 >= nv_romlen) { kprintf("[nv] gpio: no DCB pointer at 0x36\n"); return -1; }
    unsigned dver = nv_rom[dcb];
    if (dver < 0x30 || dver >= 0x42 || nv_rom32(dcb + 6) != 0x4edcbdcbu) {
        kprintf("[nv] gpio: DCB @%x ver %02x sig %08x -- not a DCB this driver trusts\n",
                dcb, dver, nv_rom32(dcb + 6));
        return -1;
    }
    if (nv_rom[dcb + 1] < 0x0c) return -1;
    unsigned gt = nv_rd16(dcb + 0x0a);
    if (!gt || gt + 4 >= nv_romlen) { kprintf("[nv] gpio: DCB has no GPIO table\n"); return -1; }
    unsigned gver = nv_rom[gt], ghdr, gcnt, glen;
    if (gver < 0x30)       { ghdr = 3; gcnt = nv_rom[gt + 2]; glen = nv_rom[gt + 1]; }
    else if (gver <= 0x41) { ghdr = nv_rom[gt + 1]; gcnt = nv_rom[gt + 2]; glen = nv_rom[gt + 3]; }
    else { kprintf("[nv] gpio: GPIO table version %02x unknown\n", gver); return -1; }

    unsigned n = 0;
    for (unsigned e = 0; e < gcnt && e < 64; e++) {
        unsigned ent = gt + ghdr + e * glen;
        if (ent + 5 >= nv_romlen) break;
        uint32_t raw = nv_rom32(ent);
        unsigned line, func, log0, log1;
        if (gver < 0x40) {
            unsigned info = nv_rd16(ent);
            line = info & 0x1f; func = (info & 0x07e0) >> 5;
            log0 = (info & 0x1800) >> 11; log1 = (info & 0x6000) >> 13;
        } else if (gver < 0x41) {
            line = raw & 0x1f; func = (raw & 0xff00) >> 8;
            log0 = (raw & 0x18000000u) >> 27; log1 = (raw & 0x60000000u) >> 29;
        } else {
            uint8_t info1 = nv_rom[ent + 4];
            line = raw & 0x3f; func = (raw & 0xff00) >> 8;
            log0 = (info1 & 0x30) >> 4; log1 = (info1 & 0xc0) >> 6;
        }
        if (func == 0xff || (match != 0xff && match != func)) continue;
        unsigned defs = !!(raw & 0x80);
        unsigned lg = defs ? log1 : log0;
        unsigned dir = !!(lg & 2), out = !!(lg & 1);
        if (g_nv_exec) {
            nv_mask(0x00d610 + line * 4, 0x00003000, ((dir ^ 1u) << 13) | (out << 12));
            nv_mask(0x00d604, 0x00000001, 0x00000001);
            uint8_t unk0 = (raw >> 16) & 0xff, unk1 = (raw >> 24) & 0x1f;
            nv_mask(0x00d610 + line * 4, 0xff, unk0);
            if (unk1) nv_mask(0x00d740 + (unk1 - 1) * 4, 0xff, line);
        }
        n++;
    }
    g_nv_gpio_driven += n;
    return (int)n;
}

static void nvgpu_devinit_run(unsigned script0, unsigned cond_table) {
    nv_cond_table = cond_table;
    int exec = 1, ops = 0;
    unsigned chip = (nv_boot0 >> 20) & 0x1ff;
    int saved_exec = g_nv_exec;
    if (chip >= 0x120 && g_nv_exec) {
        kprintf("[nv] devinit: chipset %x is Maxwell2+ -- its init scripts are PMU input, "
                "so the host interpreter runs DRY; the PMU path does the real POST\n", chip);
        g_nv_exec = 0;
    }
    kprintf("[nv] devinit: %s the script\n",
            g_nv_exec ? "** EXECUTING ** (nvexec given: this WRITES to the GPU)"
                      : "dry run (computing every read/write, touching nothing; "
                        "-append nvexec to arm it)");
    nv_vram_probe("BEFORE devinit");
    nv_clk_report("BEFORE devinit");
    int r = nv_run(script0, 0, &exec, &ops);
    kprintf("[nv] devinit: %s after %d opcode(s), exec flag %d\n",
            r == 0 ? "COMPLETED" : "ABORTED", ops, exec);
    g_nv_exec = saved_exec;
    {   uint32_t post = nv_reg_rd(0x02240c), pram = nv_reg_rd(0x619f04);
        kprintf("[nv] AFTER devinit: 0x2240c = %08x -> the card %s POSTing\n",
                post, (post & 2) ? "does NOT need" : "STILL NEEDS");
        kprintf("[nv] AFTER devinit: 0x619f04 = %08x -> PRAMIN %s\n",
                pram, (pram & 8) ? "IS NOW ENABLED" : "still not enabled");
        nv_vram_probe("AFTER devinit");
    }
    if (g_nv_skipped_vga || g_nv_skipped_i2c || g_nv_skipped_gpio)
        kprintf("[nv] devinit: drove %u GPIO line(s) to their VBIOS defaults\n", g_nv_gpio_driven);
    kprintf("[nv] devinit: register addresses -- %u had low bits set, %u carried "
            "head/OR/link FLAGS, %u were out of range after translation\n",
            g_nv_reg_lowbits, g_nv_reg_flagged, g_nv_reg_oob);
        kprintf("[nv] devinit: CONDITION_TIME ran %u time(s): %u had to WAIT for their "
                "condition, %u TIMED OUT and suspended execution\n",
                g_nv_ctime_calls, g_nv_ctime_waited, g_nv_ctime_timeouts);
        kprintf("[nv] devinit: SKIPPED %u VGA port, %u I2C, %u GPIO op(s) -- those need "
                "engines this driver does not have yet, so this is NOT a complete POST "
                "and saying so is the point\n",
                g_nv_skipped_vga, g_nv_skipped_i2c, g_nv_skipped_gpio);
}

static void nvgpu_devinit_scope(unsigned script0) {
    static uint8_t seen[256];
    static unsigned subs[32];
    int nsub = 0;
    int n = nv_walk(script0, 0, seen, subs, &nsub);
    kprintf("[nv] devinit: main script %s after %d opcode(s), %d sub-script(s) called\n",
            n < 0 ? "STOPPED" : "walked cleanly", n < 0 ? -n : n, nsub);
    for (int i = 0; i < nsub; i++) {
        int m = nv_walk(subs[i], 1, seen, subs, &nsub);
        kprintf("[nv] devinit:   sub %x: %s after %d opcode(s)\n", subs[i],
                m < 0 ? "STOPPED" : "ok", m < 0 ? -m : m);
    }
    int distinct = 0, needlogic = 0;
    for (int i = 0; i < 256; i++)
        if (seen[i]) { distinct++; if (!nv_oplen[i] && i != 0x71) needlogic++; }
    kprintf("[nv] devinit: THIS ROM's scripts use %d distinct opcode(s); %d of them are "
            "variable-length and need real interpretation (nouveau defines 69 total).\n",
            distinct, needlogic);
    kprintf("[nv] devinit: opcodes used:");
    for (int i = 0; i < 256; i++) if (seen[i]) kprintf(" %02x%s", i, nv_oplen[i] ? "" : "*");
    kprintf("   (* = variable-length)\n");
}

#define PMU_BASE 0x10a000

static void pmu_wr(uint32_t reg, uint32_t val) { nv_reg_wr(reg, val); }
static uint32_t pmu_rd(uint32_t reg) { return nv_reg_rd(reg); }

static unsigned nv_pmu_code(uint32_t dst, unsigned img, unsigned len, int sec) {
    unsigned words = 0;
    pmu_wr(PMU_BASE + 0x180, 0x01000000u | (sec ? 0x10000000u : 0u) | dst);
    unsigned i = 0;
    for (; i < len; i += 4) {
        if ((i & 0xff) == 0) pmu_wr(PMU_BASE + 0x188, (dst + i) >> 8);
        pmu_wr(PMU_BASE + 0x184, nv_rom32(img + i));
        words++;
    }
    while (i & 0xff) { pmu_wr(PMU_BASE + 0x184, 0); i += 4; words++; }
    return words;
}
static unsigned nv_pmu_data(uint32_t dst, unsigned img, unsigned len) {
    unsigned words = 0;
    pmu_wr(PMU_BASE + 0x1c0, 0x01000000u | dst);
    for (unsigned i = 0; i < len; i += 4) { pmu_wr(PMU_BASE + 0x1c4, nv_rom32(img + i)); words++; }
    return words;
}
static uint32_t nv_pmu_args(uint32_t argp, uint32_t argi) {
    pmu_wr(PMU_BASE + 0x1c0, argp);
    pmu_wr(PMU_BASE + 0x1c0, pmu_rd(PMU_BASE + 0x1c4) + argi);
    return pmu_rd(PMU_BASE + 0x1c4);
}

static int nvgpu_pmu_devinit(unsigned da, unsigned bit_i_off) {
    unsigned boot_rom = da + 0x30;
    uint32_t boot_pmu = nv_rom32(da + 0x10) + nv_rom32(da + 0x18);
    unsigned boot_sz  = nv_rom32(da + 0x1c) - nv_rom32(da + 0x18);
    unsigned code_sz  = nv_rom32(da + 0x20);
    unsigned data_rom = da + 0x30 + nv_rom32(da + 0x24);
    uint32_t data_pmu = nv_rom32(da + 0x28);
    unsigned data_sz  = nv_rom32(da + 0x2c);
    uint32_t init_pmu = nv_rom32(da + 0x08), args_pmu = nv_rom32(da + 0x0c);

    kprintf("[nv] pmu: %s DEVINIT\n", g_nv_exec
            ? "** UPLOADING AND EXECUTING **" : "dry run (no register is written)");

    if (g_nv_exec) {
        pmu_wr(PMU_BASE + 0x048, pmu_rd(PMU_BASE + 0x048) & ~3u);
        pmu_wr(PMU_BASE + 0x014, 0xFFFFFFFFu);
        for (int pass = 0; pass < 2; pass++) {
            pmu_wr(PMU_BASE + 0x3c0, pmu_rd(PMU_BASE + 0x3c0) | 1u);
            nv_mdelay(1);
            pmu_wr(PMU_BASE + 0x3c0, pmu_rd(PMU_BASE + 0x3c0) & ~1u);
            int ok = 0;
            for (int t = 0; t < 10; t++) {
                if (!(pmu_rd(PMU_BASE + 0x10c) & 6)) { ok = 1; break; }
                nv_mdelay(1);
            }
            if (!ok) {
                kprintf("[nv] pmu: falcon memory scrubbing never finished (pass %d, "
                        "0x10a10c=%08x) -- refusing to upload into a falcon that is not ready\n",
                        pass, pmu_rd(PMU_BASE + 0x10c));
                return -1;
            }
        }
        pmu_wr(PMU_BASE + 0x084, nv_reg_rd(0x000000));
        kprintf("[nv] pmu: falcon reset complete (engine-reset pulse x2, scrubbing done)\n");
    }

    unsigned wb = nv_pmu_code(boot_pmu, boot_rom, boot_sz, 0);
    unsigned wc = nv_pmu_code(boot_pmu + boot_sz, boot_rom + boot_sz, code_sz, 1);
    unsigned wd = nv_pmu_data(data_pmu, data_rom, data_sz);
    kprintf("[nv] pmu:   boot %u word(s) -> %x | code %u -> %x | data %u -> %x\n",
            wb, boot_pmu, wc, boot_pmu + boot_sz, wd, data_pmu);

    if (g_nv_exec) {
        uint32_t at = nv_pmu_args(args_pmu + 0x08, 0x08);
        nv_pmu_data(at, nv_rd16(bit_i_off + 0x14), nv_rd16(bit_i_off + 0x16));
        uint32_t bs = nv_pmu_args(args_pmu + 0x08, 0x10);
        nv_pmu_data(bs, nv_rd16(bit_i_off + 0x18), nv_rd16(bit_i_off + 0x1a));
        pmu_wr(0x10a040, 0x00005000);
        pmu_wr(PMU_BASE + 0x104, init_pmu);
        pmu_wr(PMU_BASE + 0x10c, 0x00000000);
        pmu_wr(PMU_BASE + 0x100, 0x00000002);
        int done = 0;
        for (int t = 0; t < 2000000; t++)
            if (pmu_rd(0x10a040) & 0x00002000) { done = 1; break; }
        kprintf("[nv] pmu: DEVINIT %s (0x10a040 = %x)\n",
                done ? "SIGNALLED COMPLETE" : "TIMED OUT", pmu_rd(0x10a040));
        {   uint32_t post = nv_reg_rd(0x02240c);
            kprintf("[nv] AFTER PMU devinit: 0x2240c = %08x -> the card %s POSTing\n", post,
                    (post & 2) ? "does NOT need" : "STILL NEEDS");
            { extern int g_nv_posted_ext; g_nv_posted_ext = !!(post & 2); }
            nv_vram_probe("AFTER PMU devinit");
            nv_clk_report("AFTER PMU devinit");
            if (post & 2) {
                nv_top_report();
                if (nv_mmu_bar1_test()) nv_channel_test();
                task_create_stack(nvgpu_late_task, 0, 0, 64 * 1024);
            }
        }
        return done ? 0 : -1;
    }
    kprintf("[nv] pmu:   would then load tables from BIT 'I' +14/+16 (%x/%u) and boot "
            "scripts +18/+1a (%x/%u), set 0x10a040=0x5000, exec at %x and wait for "
            "bit 0x2000\n", nv_rd16(bit_i_off + 0x14), nv_rd16(bit_i_off + 0x16),
            nv_rd16(bit_i_off + 0x18), nv_rd16(bit_i_off + 0x1a), init_pmu);
    return 0;
}

static int nvgpu_pmu_find(unsigned bit_p_off, unsigned bit_p_len, unsigned bit_p_ver) {
    if (bit_p_ver != 2 || bit_p_len < 4) {
        kprintf("[nv] pmu: BIT 'p' is version %u length %u; nouveau requires v2 len>=4\n",
                bit_p_ver, bit_p_len);
        return -1;
    }
    unsigned tbl = nv_rom32(bit_p_off);
    kprintf("[nv] pmu: BIT 'p' @ %x: %02x %02x %02x %02x %02x %02x -> table %x\n",
            bit_p_off, nv_rom[bit_p_off], nv_rom[bit_p_off+1], nv_rom[bit_p_off+2],
            nv_rom[bit_p_off+3], nv_rom[bit_p_off+4], nv_rom[bit_p_off+5], tbl);
    if (tbl && tbl + 16 < nv_romlen)
        kprintf("[nv] pmu: bytes at %x: %02x %02x %02x %02x %02x %02x %02x %02x "
                "%02x %02x %02x %02x %02x %02x %02x %02x\n", tbl,
                nv_rom[tbl+0],nv_rom[tbl+1],nv_rom[tbl+2],nv_rom[tbl+3],
                nv_rom[tbl+4],nv_rom[tbl+5],nv_rom[tbl+6],nv_rom[tbl+7],
                nv_rom[tbl+8],nv_rom[tbl+9],nv_rom[tbl+10],nv_rom[tbl+11],
                nv_rom[tbl+12],nv_rom[tbl+13],nv_rom[tbl+14],nv_rom[tbl+15]);
    if (!tbl || nv_A(tbl) >= nv_romlen) {
        kprintf("[nv] pmu: table pointer %x is outside the %u-byte ROM\n", tbl, nv_romlen);
        return -1;
    }
    unsigned ver = nv_rom8(tbl), hdr = nv_rom8(tbl+1), len = nv_rom8(tbl+2), cnt = nv_rom8(tbl+3);
    kprintf("[nv] pmu: table @ %x  ver %02x header %u entry %u count %u\n",
            tbl, ver, hdr, len, cnt);
    if (!len || !cnt || nv_A(tbl + hdr + cnt * len) > nv_romlen) {
        kprintf("[nv] pmu: that header does not fit the ROM -- misparse, not data.\n");
        return -1;
    }
    if (cnt > 32 || hdr > 64 || len > 64) {
        unsigned hits = 0, where = 0;
        for (unsigned o = 0x100; o + 0x40 < nv_romlen; o += 4) {
            unsigned h = nv_rom[o+1], l = nv_rom[o+2], c = nv_rom[o+3];
            if (h < 4 || h > 32 || l < 4 || l > 32 || c < 1 || c > 24) continue;
            if (o + h + c * l > nv_romlen) continue;
            unsigned devinit = 0, plausible = 1;
            for (unsigned i = 0; i < c && plausible; i++) {
                unsigned e = o + h + i * l, ty = nv_rom8(e), dp = nv_rom32(e + 2);
                if (ty == 0x04) devinit = dp;
                if (dp && (dp >= nv_romlen)) plausible = 0;
            }
            if (plausible && devinit && devinit + 0x30 < nv_romlen) {
                if (hits < 4) kprintf("[nv] pmu: candidate table @ %x (hdr %u entry %u count %u), "
                                      "DEVINIT data @ %x\n", o, h, l, c, devinit);
                hits++; where = o;
            }
        }
        kprintf("[nv] pmu: scan found %u candidate table(s)%s\n", hits,
                hits == 1 ? " -- one is a usable answer" : hits ? " -- ambiguous" : "");
        if (hits == 1) kprintf("[nv] pmu: stated pointer %x, found %x, delta %d\n",
                               nv_rom32(bit_p_off), where, (int)where - (int)nv_rom32(bit_p_off));

        kprintf("[nv] pmu: header %u entries of %u bytes is not a PMU table -- "
                "refusing to print %u lines of noise.\n", cnt, len, cnt);
        return -1;
    }
    int found = 0;
    for (unsigned i = 0; i < cnt; i++) {
        unsigned e = tbl + hdr + i * len;
        unsigned type = nv_rom8(e), da = nv_rom32(e + 2);
        const char *what = type == 0x04 ? "  <-- DEVINIT" : type == 0x01 ? "  <-- PRE_OS" : "";
        kprintf("[nv] pmu:   [%u] type %02x data %x%s\n", i, type, da, what);
        if (type != 0x04) continue;
        if (!da || nv_A(da + 0x30) > nv_romlen) {
            kprintf("[nv] pmu:   DEVINIT descriptor at %x is out of range\n", da);
            continue;
        }
        unsigned boot_rom = da + 0x30;
        unsigned boot_pmu = nv_rom32(da + 0x10) + nv_rom32(da + 0x18);
        unsigned boot_sz  = nv_rom32(da + 0x1c) - nv_rom32(da + 0x18);
        unsigned code_sz  = nv_rom32(da + 0x20);
        unsigned data_rom = da + 0x30 + nv_rom32(da + 0x24);
        unsigned data_pmu = nv_rom32(da + 0x28);
        unsigned data_sz  = nv_rom32(da + 0x2c);
        kprintf("[nv] pmu:     init_addr_pmu %x  args_addr_pmu %x\n",
                nv_rom32(da + 0x08), nv_rom32(da + 0x0c));
        kprintf("[nv] pmu:     boot: rom %x -> pmu %x, %u bytes\n", boot_rom, boot_pmu, boot_sz);
        kprintf("[nv] pmu:     code: rom %x -> pmu %x, %u bytes\n",
                boot_rom + boot_sz, boot_pmu + boot_sz, code_sz);
        kprintf("[nv] pmu:     data: rom %x -> pmu %x, %u bytes\n", data_rom, data_pmu, data_sz);
        int sane = boot_sz && boot_sz < 0x10000 && code_sz && code_sz < 0x40000 &&
                   data_sz < 0x40000 && nv_A(boot_rom + boot_sz + code_sz) <= nv_romlen &&
                   nv_A(data_rom + data_sz) <= nv_romlen;
        kprintf("[nv] pmu:     %s\n", sane
                ? "sizes and ranges are sane -- this is a real PMU image to upload."
                : "** THESE SIZES ARE NOT PLAUSIBLE. Do not upload this. **");
        found = sane;
        if (sane) nvgpu_pmu_devinit(da, g_nv_bit_i);
    }
    if (!found) kprintf("[nv] pmu: no usable DEVINIT (type 0x04) application found.\n");
    return found ? 0 : -1;
}

static int nvgpu_devinit_tables(unsigned bit_i_off, unsigned bit_i_len) {
    static const struct { unsigned off; const char *name; } tbl[] = {
        { 0x00, "script" }, { 0x02, "macro index" }, { 0x04, "macro" },
        { 0x06, "condition" }, { 0x08, "io condition" },
        { 0x0a, "io flag condition" }, { 0x0c, "function" }, { 0x10, "xlat" },
    };
    for (unsigned k = 0; k < sizeof tbl / sizeof tbl[0]; k++) {
        if (bit_i_len < tbl[k].off + 2) continue;
        unsigned v = nv_rd16(bit_i_off + tbl[k].off);
        if (v) kprintf("[nv] devinit:   %s table @ %x\n", tbl[k].name, v);
    }
    unsigned st = nv_rd16(bit_i_off + 0x00);
    if (!st) { kprintf("[nv] devinit: no script table -- nothing to execute.\n"); return -1; }

    int n = 0;
    for (int i = 0; i < 16; i++) {
        unsigned p = nv_rd16(st + i * 2);
        if (!p) break;
        n++;
        unsigned op = (p < nv_romlen) ? nv_rom[p] : 0xFFFF;
        kprintf("[nv] devinit:   script[%d] @ %x, first byte %02x%s\n", i, p, op,
                op > 0xAA ? "  <-- NOT A VALID OPCODE (max is 0xaa)" : "");
        if (p + 8 < nv_romlen)
            kprintf("[nv] devinit:     %02x %02x %02x %02x %02x %02x %02x %02x\n",
                    nv_rom[p], nv_rom[p+1], nv_rom[p+2], nv_rom[p+3],
                    nv_rom[p+4], nv_rom[p+5], nv_rom[p+6], nv_rom[p+7]);
    }
    kprintf("[nv] devinit: %d script(s) in the table at %x\n", n, st);
    if (n) {
        nvgpu_devinit_scope(nv_rd16(st));
        nvgpu_devinit_run(nv_rd16(st), nv_rd16(bit_i_off + 0x06));
    }
    return n ? 0 : -1;
}

int nvgpu_bit_probe(void) { return nvgpu_bit(); }

static void nvgpu_vram(void) {
    if (!nv_bar0) return;
    unsigned chip = (nv_boot0 >> 20) & 0x1ff;
    if (chip >= 0x132 && chip <= 0x13f) { nv_vram_probe("at init"); return; }
    uint32_t fbps  = nv_reg_rd(0x022438);
    uint32_t fbpao = nv_reg_rd(0x021c14);
    uint32_t fbpas = nv_reg_rd(0x022458);
    uint32_t dis   = nv_reg_rd(0x021d38);
    if (!fbps || fbps > 32 || !fbpas || fbpas > 32) {
        kprintf("[nv] fb: FBP layout reads fbps=%x fbpas=%x -- not plausible, so the "
                "card is not answering these registers; no VRAM size claimed.\n",
                fbps, fbpas);
        return;
    }
    uint32_t total = 0; unsigned live = 0;
    for (uint32_t fbp = 0; fbp < fbps; fbp++) {
        if (dis & (1u << fbp)) continue;
        uint32_t fbpa = fbp * fbpas, sub = 0;
        for (uint32_t k = 0; k < fbpas; k++, fbpa++) {
            if (fbpao & (1u << fbpa)) continue;
            uint32_t v = nv_reg_rd(0x90020c + fbpa * 0x4000);
            if ((v & 0xFFF00000u) == 0xBAD00000u) {
                kprintf("[nv] fb: FBPA %u size reads %08x -- a PRI error, not a size; no VRAM size claimed.\n", fbpa, v);
                return;
            }
            sub += v;
        }
        if (sub) { live++; total += sub; }
    }
    kprintf("[nv] fb: %u FBP(s), %u per-FBP FBPA(s), %u live -> %u MiB of VRAM\n",
            fbps, fbpas, live, total);
    kprintf("[nv] fb: %s\n", total == 2048
            ? "2048 MiB -- matches what nouveau reports for this card on the host."
            : "that is NOT the 2048 MiB nouveau reports for this card; the walk is wrong.");
}

int nvgpu_present(void)   { return nv.valid; }
uint32_t nvgpu_boot0(void){ return nv_boot0; }
int g_nv_posted_ext;
int nvgpu_drm_ok(void) { return nv.valid && g_nv_posted_ext; }
void nvgpu_pci_bdf(unsigned *b, unsigned *s, unsigned *f) { *b = nv.bus; *s = nv.slot; *f = nv.func; }
uint16_t nvgpu_device_id(void) { return nv.device_id; }
uint32_t nvgpu_pci_cfg(unsigned off) { return nv.valid ? pci_read32(nv.bus, nv.slot, nv.func, off & 0xfc) : 0; }
uint64_t nvgpu_vram_bytes(void) { return (uint64_t)g_nv_vram_mib << 20; }

int nvgpu_init(void) {
    for (int bus = 0; bus < 256 && !nv.valid; bus++)
        for (int slot = 0; slot < 32 && !nv.valid; slot++)
            for (int func = 0; func < 8; func++) {
                uint32_t id = pci_read32((uint8_t)bus, (uint8_t)slot, (uint8_t)func, 0x00);
                if ((id & 0xFFFF) != NV_VENDOR) continue;
                uint32_t cls = pci_read32((uint8_t)bus, (uint8_t)slot, (uint8_t)func, 0x08);
                if (((cls >> 24) & 0xFF) != 0x03) continue;
                nv.bus = (uint8_t)bus; nv.slot = (uint8_t)slot; nv.func = (uint8_t)func;
                nv.vendor_id = 0x10DE; nv.device_id = (uint16_t)(id >> 16);
                nv.class_id = 0x03; nv.valid = 1;
                break;
            }

    if (!nv.valid) {
        kprintf("[nv] NO NVIDIA DISPLAY DEVICE ON THE PCI BUS. If this VM was "
                "meant to have one passed through, the passthrough did not "
                "happen -- check hostpci and the IOMMU group, not this driver.\n");
        return -1;
    }
    kprintf("[nv] found NVIDIA %04x:%04x at %02x:%02x.%x\n",
            nv.vendor_id, nv.device_id, nv.bus, nv.slot, nv.func);

    uint64_t b0 = 0, b0sz = 0;
    for (int i = 0; i < 6; i++) {
        uint64_t sz; int is64;
        uint64_t base = bar_probe(&nv, i, &sz, &is64);
        if (base || sz)
            kprintf("[nv]   BAR%d %s base %lx size %lu %s\n", i, is64 ? "64-bit" : "32-bit",
                    (unsigned long)base, (unsigned long)(sz >= (1u<<20) ? sz >> 20 : sz >> 10),
                    sz >= (1u<<20) ? "MiB" : "KiB");
        if (i == 0) { b0 = base; b0sz = sz; }
        if (i == 1) { g_nv_bar1_phys = base; g_nv_bar1_size = sz; }
        if (is64) i++;
    }

    if (!b0 || !b0sz) {
        kprintf("[nv] BAR0 is not assigned -- no register window, cannot continue.\n");
        return -1;
    }
    uint64_t maplen = b0sz > (16u << 20) ? (16u << 20) : b0sz;
    nv_bar0 = map_mmio(b0, maplen);
    if (!nv_bar0) { kprintf("[nv] could not map BAR0\n"); return -1; }

    {
        static const uint32_t probe[] = { 0x001700, 0x000200, 0x022400 };
        for (unsigned i = 0; i < sizeof probe / sizeof probe[0]; i++) {
            volatile uint32_t *r = (volatile uint32_t *)(nv_bar0 + probe[i]);
            uint32_t save = *r;
            if ((save & 0xFFF00000u) == 0xBAD00000u) {
                kprintf("[nv] MMIO probe %06x: reads %08x -- PRI error, register not "
                        "reachable (not a write-path failure)\n", probe[i], save);
                continue;
            }
            *r = save ^ 0x00000001u;
            uint32_t rb = *r;
            *r = save;
            kprintf("[nv] MMIO probe %06x: was %08x, wrote %08x, read %08x -- writes %s\n",
                    probe[i], save, save ^ 1u, rb,
                    rb == (save ^ 1u) ? "LAND HERE" :
                    rb == save ? "are IGNORED here (read-only or gated)" : "read back differently");
        }
    }

    nv_boot0 = nv_rd32(NV_PMC_BOOT_0);
    if (nv_boot0 == 0xFFFFFFFFu || nv_boot0 == 0) {
        kprintf("[nv] PMC_BOOT_0 reads %08x -- that is the bus answering, not the "
                "chip. The BAR is mapped but the device is not responding.\n", nv_boot0);
        return -1;
    }
    unsigned chipset = (nv_boot0 >> 20) & 0x1FF;
    kprintf("[nv] PMC_BOOT_0 = %08x -> chipset 0x%x, revision %02x\n",
            nv_boot0, chipset, nv_boot0 & 0xFF);
    kprintf("[nv] %s\n",
            chipset == 0x138 ? "GP108 (GT 1030): devinit is PMU-only and its VBIOS "
                               "descriptor is invalid -- see M2373/M2374."
          : chipset == 0x106 ? "GK208B (GT 710): KEPLER. devinit runs init scripts on "
                               "the CPU and needs no signed firmware."
                             : "An NVIDIA chip is answering, but not one this campaign "
                               "has a plan for -- check which card got passed.");
    {   uint32_t p = nv_reg_rd(0x02240c);
        kprintf("[nv] 0x2240c = %08x -> the card %s POSTing\n", p,
                (p & 2) ? "does NOT need" : "NEEDS");
    }
    nvgpu_vram();
    if (nvgpu_vbios() == 0) nvgpu_bit();
    return 0;
}
