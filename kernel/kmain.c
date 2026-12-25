#include "console.h"
#include "vga.h"
#include "gdt.h"
#include "unixsock.h"
#include "wayland.h"
#include "syscall.h"
#include "linuxabi.h"
#include "interrupts.h"
#include "timer.h"
#include "keyboard.h"
#include "serial.h"
#include "pmm.h"
#include "vmm.h"
#include "kheap.h"
#include "acpi.h"
#include "hpet.h"
#include "smp.h"
#include "ioapic.h"
#include "smpthread.h"
#include "multiboot.h"
#include "gdbstub.h"
#include "random.h"
#include "vdso.h"
#include "measure.h"
#include "task.h"
#include "app.h"
#include "fat32.h"
#include "vfs.h"
#include "partition.h"
#include "blockdev.h"
#include "ext2.h"
#include "rtc.h"
#include "dm.h"
#include "ata.h"
#include "journal.h"
#include "pci.h"
#include "nvgpu.h"
#include "ahci.h"
#include "virtio_blk.h"
#include "virtio_rng.h"
#include "virtio_console.h"
#include "bpf.h"
#include "nvme.h"
#include "floppy.h"
#include "virtio_net.h"
#include "virtio_gpu.h"
#include "svga.h"
#include "nic.h"
#include "e1000.h"
#include "net.h"
#include "netcon.h"
#include "fbcon.h"
#include "fb.h"
#include "string.h"
#include "mouse.h"
#include "usb.h"
#include "usb_storage.h"
#include "atapi.h"
#include "usb_kbd.h"
#include "ehci.h"
#include "xhci.h"
#include "speaker.h"
#include "audio.h"
#include "hda.h"
#include "ipcselftest.h"
#include "module.h"
#include "desktop.h"
#include <stdint.h>

extern void fpu_init(void);

static volatile uint64_t spin_count;
static volatile int       demo_stop;
static volatile int       worker_done;

static void spin_worker(void) {
    while (!demo_stop)
        spin_count++;
    worker_done = 1;
    task_exit();
}

static volatile int iso_live;

static void iso_worker(void) {
    int id = task_current_id();
    volatile int *v = (volatile int *)0x40000000;
    *v = id * 100;
    for (int i = 0; i < 3; i++) {
        kprintf("    [proc %d] *0x40000000 = %d (mine=%d)%s\n",
                id, *v, id * 100, (*v == id * 100) ? "  isolated" : "  LEAK!");
        task_yield();
    }
    iso_live--;
    task_exit();
}

static void isolation_demo(void) {
    kprintf("[demo] memory isolation: 3 processes each map a PRIVATE page at the\n");
    kprintf("       same address 0x40000000 and write their id; none see another's:\n");
    iso_live = 3;
    for (int i = 0; i < 3; i++) {
        uint64_t cr3 = vmm_create_address_space();
        vmm_map_to(cr3, 0x40000000, pmm_alloc_frame(), PTE_WRITABLE | PTE_USER | PTE_NX);
        task_create(iso_worker, cr3, 0);
    }
    while (iso_live > 0)
        task_yield();
    kprintf("[demo] all isolated => each process has its own address space.\n\n");
}

static void preemption_demo(void) {
    kprintf("[demo] preemption: spawning a worker stuck in an infinite,\n");
    kprintf("       never-yielding loop. Under cooperative scheduling this\n");
    kprintf("       would freeze main forever. With preemption, both run:\n");
    task_create(spin_worker, 0, 0);
    for (int i = 0; i < 2; i++) {
        uint64_t target = timer_ticks() + 5;
        while (timer_ticks() < target) { }
        kprintf("    [main] alive at %lu ticks  |  worker spin_count = %lu\n",
                timer_ticks(), spin_count);
    }
    demo_stop = 1;
    while (!worker_done)
        task_yield();
    kprintf("[demo] worker counted to %lu while main kept printing"
            " => preemption works.\n\n", spin_count);
}

static int cmdline_has(const char *hay, const char *needle) {
    for (const char *p = hay; *p; p++) {
        const char *a = p, *b = needle;
        while (*a && *b && *a == *b) { a++; b++; }
        if (!*b) return 1;
    }
    return 0;
}

static int cmdline_has_word(const char *hay, const char *needle) {
    for (const char *p = hay; *p; p++) {
        if (p != hay && p[-1] != ' ') continue;
        const char *a = p, *b = needle;
        while (*a && *b && *a == *b) { a++; b++; }
        if (!*b && (!*a || *a == ' ' || *a == '=')) return 1;
    }
    return 0;
}

static void cpu_harden_core(int announce);
static void cpu_harden(void) { cpu_harden_core(1); }
void cpu_harden_ap(void) { cpu_harden_core(0); }
static void cpu_harden_core(int announce) {
    uint32_t a, b, c, d;
    __asm__ volatile("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(0u), "c"(0u));
    if (a < 7) { if (announce) kprintf("[cpu] CPUID leaf 7 unavailable; no SMEP/UMIP\n"); return; }
    __asm__ volatile("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(7u), "c"(0u));
    int have_smep = (b >> 7) & 1;
    int have_umip = (c >> 2) & 1;
    uint64_t cr4; __asm__ volatile("mov %%cr4, %0" : "=r"(cr4));
    if (have_smep) cr4 |= (1ull << 20);
    if (have_umip) cr4 |= (1ull << 11);
    __asm__ volatile("mov %0, %%cr4" :: "r"(cr4) : "memory");
    uint64_t now; __asm__ volatile("mov %%cr4, %0" : "=r"(now));
    if (announce)
        kprintf("[ ok ] CPU hardening: SMEP=%d UMIP=%d (CR4=%lx)\n",
                (int)((now >> 20) & 1), (int)((now >> 11) & 1), (unsigned long)now);
}

#define MULTIBOOT2_MAGIC 0x36d76289u
static struct multiboot_info       mb1_shim;
static struct multiboot_mmap_entry mb1_shim_mmap[96];
static char                        mb1_shim_cmdline[256];
static uint64_t mb2_to_mb1(uint64_t mb2) {
    const uint8_t *p = (const uint8_t *)(uintptr_t)mb2;
    uint32_t total = *(const uint32_t *)p;
    memset(&mb1_shim, 0, sizeof mb1_shim);
    int nm = 0;
    for (uint32_t off = 8; off + 8 <= total; ) {
        const uint8_t *tag = p + off;
        uint32_t type = *(const uint32_t *)tag;
        uint32_t size = *(const uint32_t *)(tag + 4);
        if (type == 0) break;
        if (type == 1) {
            const char *s = (const char *)(tag + 8);
            uint32_t i = 0;
            while (i < sizeof mb1_shim_cmdline - 1 && s[i]) { mb1_shim_cmdline[i] = s[i]; i++; }
            mb1_shim_cmdline[i] = 0;
            mb1_shim.cmdline = (uint32_t)(uintptr_t)mb1_shim_cmdline;
            mb1_shim.flags  |= (1u << 2);
        } else if (type == 4) {
            mb1_shim.mem_lower = *(const uint32_t *)(tag + 8);
            mb1_shim.mem_upper = *(const uint32_t *)(tag + 12);
            mb1_shim.flags |= MULTIBOOT_FLAG_MEM;
        } else if (type == 6) {
            uint32_t esz = *(const uint32_t *)(tag + 8);
            if (esz >= 24)
                for (const uint8_t *e = tag + 16; e + esz <= tag + size && nm < 96; e += esz) {
                    mb1_shim_mmap[nm].size = 20;
                    mb1_shim_mmap[nm].addr = *(const uint64_t *)e;
                    mb1_shim_mmap[nm].len  = *(const uint64_t *)(e + 8);
                    mb1_shim_mmap[nm].type = *(const uint32_t *)(e + 16);
                    nm++;
                }
        } else if (type == 8) {
            mb1_shim.framebuffer_addr   = *(const uint64_t *)(tag + 8);
            mb1_shim.framebuffer_pitch  = *(const uint32_t *)(tag + 16);
            mb1_shim.framebuffer_width  = *(const uint32_t *)(tag + 20);
            mb1_shim.framebuffer_height = *(const uint32_t *)(tag + 24);
            mb1_shim.framebuffer_bpp    = *(const uint8_t  *)(tag + 28);
            mb1_shim.framebuffer_type   = *(const uint8_t  *)(tag + 29);
            mb1_shim.flags |= MULTIBOOT_FLAG_FB;
        }
        off += (size + 7u) & ~7u;
    }
    if (nm) {
        mb1_shim.mmap_addr   = (uint32_t)(uintptr_t)mb1_shim_mmap;
        mb1_shim.mmap_length = (uint32_t)(nm * (int)sizeof(struct multiboot_mmap_entry));
        mb1_shim.flags |= MULTIBOOT_FLAG_MMAP;
    }
    return (uint64_t)(uintptr_t)&mb1_shim;
}

static volatile int g_kstack_overflow_test;
static volatile int g_ustack_overflow_test;
static volatile int g_wx_test;
static volatile int g_smep_test;
static volatile int g_e2big_test;
static volatile int g_lxmapcmp;
static volatile int g_e2pcrace_test;
static volatile int g_smpthread_test;
static volatile int g_smpsched_test;
static volatile int g_journal_test;
static volatile int g_fatjournal_test;
static volatile int g_noprobes;
static volatile int g_force_probes;
static volatile int g_lxfull_test;
static volatile int g_lxtool_test;
static volatile int g_lxnode_test;
static volatile int g_lxinet_test;
static volatile int g_lxport;
static volatile int g_lxsigctx;
static volatile int g_lxjava;
static volatile int g_lxnvdrm;
static volatile int g_lxdrm;
static volatile int g_lxgl;
static volatile int g_lxdns_spawned;
static volatile int g_lxdns;
static volatile int g_fftest;
static volatile int g_wlraw;

static volatile int g_lxstress;
static volatile int g_lxcage;
static volatile int g_ffwl;
static volatile int g_ffshow;
int g_fbres_w, g_fbres_h;
static volatile int g_ffdata;
static void ext2_cache_drop_hook(void *ctx, uint64_t lba, uint32_t n) {
    blockdev_drop_cache((int)(intptr_t)ctx, lba, n);
}
static int ext2_raw_read_hook(void *ctx, uint64_t lba, uint32_t n, void *buf) {
    return blockdev_read_raw((int)(intptr_t)ctx, lba, n, buf);
}
static volatile int g_wlmt;
static volatile int g_ffnowr;
static volatile int g_ffe10s;
static volatile int g_lxgtk3;
static volatile int g_lxgtk;
static volatile int g_ffurl;
static volatile int g_gtksub;
static volatile int g_ffimsimple;
static volatile int g_ffimlog;
#define FF_MAXTABS 8
static volatile int g_ffnav;
static volatile int g_ffin;
static volatile int g_ffnet;
static void ffshow_watch_task(void) {
    extern uint64_t g_pf_count;
    unsigned long ps = lx_syscalls_made();
    uint64_t pf0 = g_pf_count;
    int seen = 0;
    for (int k = 0; k < 80; k++) {
        task_sleep_ms(15000);
        unsigned long ns = lx_syscalls_made();
        uint64_t pf1 = g_pf_count;
        uint32_t pw = 0, ph = 0;
        wl_largest_window(&pw, &ph);
        kprintf("[ffshow] t=%ds: largest window %ux%u, %u Wayland client(s), "
                "+%lu syscalls, +%lu faults\n", (k + 1) * 15, pw, ph,
                wl_clients_connected(), ns - ps, (unsigned long)(pf1 - pf0));
        if (ns == ps) {
            static int dumped;
            if (dumped++ < 2) {
                int bp = app_biggest_pid();
                kprintf("[ffshow] ZERO syscalls in that interval -- every Linux thread is "
                        "blocked. Who is waiting for what:\n");
                app_wait_summary(bp > 0 ? bp : 0);
                app_futex_dump();
                lx_trace_dump_last("the last calls before everything stopped", 24);
            }
        }
        ps = ns; pf0 = pf1;
        wl_fs_health_line();
        {   int cpid = 0, csig = lx_fatal_signal(&cpid);
            if (csig) kprintf("[ffshow] *** pid %d CRASHED with signal %d -- what is on the "
                              "screen from here is the corpse ***\n", cpid, csig); }
        if (pw >= 640 && ph >= 480) {
            {   extern void lx_syscall_top(int);
                extern void lx_syscall_time_top(int);
                lx_syscall_top(6);
                lx_syscall_time_top(6); }
            {   static uint64_t pc, psx, ph2;
                uint64_t c = 0, se = 0, h = 0, cx = 0, chh = 0;
                ata_io_stats(&c, &se, &h, &cx, &chh);
                kprintf("[diskrate] +%lu command(s), +%lu sector(s), +%lu cache hit(s) "
                        "since the last sample\n",
                        (unsigned long)(c > pc ? c - pc : 0),
                        (unsigned long)(se > psx ? se - psx : 0),
                        (unsigned long)(h > ph2 ? h - ph2 : 0));
                pc = c; psx = se; ph2 = h; }
            int onscreen = wl_page_probe(0x101820);
            if (onscreen && !seen) {
                seen = 1;
                kprintf("[time] PAGE ON SCREEN at %lu ms since boot -- it is on the "
                        "display right now; go and look at it\n", (unsigned long)timer_ms());
            }
            if (!onscreen) {
                int bp = app_biggest_pid();
                app_wait_summary(bp > 0 ? bp : 0);
            }
        }
    }
    kprintf("[ffshow] the watcher has finished its window; the desktop keeps running\n");
}

static volatile int g_wltest;
static volatile int g_lxdesktop;
static volatile int g_ffmozlog;
static volatile int g_ffgl;
static volatile int g_ffshot;
static volatile int g_lxclaude_test;
static volatile int g_lxask;
static volatile int g_lxbash;
static volatile int g_ffnavlog;
static volatile int g_wlspy;
static volatile int g_lxedit;
static volatile int g_termtest;
static volatile int g_lxhist;
static volatile int g_lxbuild_test;
static volatile int g_lxgcc_test;
static volatile int g_lxtrace_make;
static volatile int g_lxfault_test;
static volatile int g_diskbench;
static volatile int g_lxabi_test;
static volatile int g_netcon;
static volatile int g_nodisk;
static volatile int g_nonetdemo;
static volatile int g_selftest;
static volatile int g_watchdog;
static volatile int g_wdhang;

static int __attribute__((noinline)) kstack_blow(int d) {
    volatile char buf[512];
    for (int i = 0; i < 512; i++) buf[i] = (char)(d + i);
    int r = 0;
    if (g_kstack_overflow_test) r = kstack_blow(d + 1);
    return r + buf[(unsigned)d & 511];
}
static void kstack_overflow_task(void) {
    kprintf("[kstacktest] deliberately overflowing this task's kernel stack...\n");
    volatile int sink = kstack_blow(0);
    (void)sink;
}

static volatile unsigned char wx_nx_buf[16];
static void wx_test(void) {
    wx_nx_buf[0] = 0xC3;
    kprintf("[wxtest] calling into a no-execute .bss buffer (W^X/NX must fault)...\n");
    ((void (*)(void))(void *)wx_nx_buf)();
    kprintf("[wxtest] FAILED: executed bytes from a no-execute data page -- W^X is NOT enforced!\n");
}

static void smep_test(void) {
    uint64_t va = 0xFFFF903800000000ull;
    uint64_t frame = pmm_alloc_frame();
    if (!frame || vmm_map(va, frame, PTE_WRITABLE | PTE_USER) != 0) {
        if (frame) pmm_free_frame(frame);
        kprintf("[smeptest] setup failed (OOM) -- skipping\n");
        return;
    }
    *(volatile unsigned char *)va = 0xC3;
    kprintf("[smeptest] executing a ring-3 (user) page from ring 0 (SMEP must fault)...\n");
    ((void (*)(void))(void *)va)();
    kprintf("[smeptest] FAILED: the kernel executed a user page -- SMEP is NOT enforced!\n");
    vmm_unmap(va); pmm_free_frame(frame);
}

#define SMPTT_THREADS 4
#define SMPTT_ITERS   200000
struct smpthread_test_ctx { volatile long *counter; int core_seen; };
static void smpthread_test_worker(void *argp) {
    struct smpthread_test_ctx *c = argp;
    c->core_seen = smp_current_cpu();
    for (int i = 0; i < SMPTT_ITERS; i++) {
        __atomic_add_fetch(c->counter, 1, __ATOMIC_SEQ_CST);
        if ((i & 4095) == 0) smp_thread_yield();
    }
}
static void smpthread_test(void) {
    kprintf("[smpthreadtest] spawning %d real kernel threads across cores...\n", SMPTT_THREADS);
    volatile long counter = 0;
    struct smpthread_test_ctx ctx[SMPTT_THREADS];
    smp_thread_t *th[SMPTT_THREADS];
    for (int i = 0; i < SMPTT_THREADS; i++) {
        ctx[i].counter = &counter; ctx[i].core_seen = -1;
        th[i] = smp_thread_spawn(smpthread_test_worker, &ctx[i]);
    }
    for (int i = 0; i < SMPTT_THREADS; i++) smp_thread_join(th[i]);

    int seen[SMPTT_THREADS], nseen = 0;
    for (int i = 0; i < SMPTT_THREADS; i++) {
        int c = ctx[i].core_seen, dup = 0;
        for (int j = 0; j < nseen; j++) if (seen[j] == c) dup = 1;
        if (!dup) seen[nseen++] = c;
        kprintf("[smpthreadtest]   thread %d ran on core apic=%d\n", i, c);
    }
    long want = (long)SMPTT_THREADS * SMPTT_ITERS;
    kprintf("[smpthreadtest] counter=%ld (want %ld), %d distinct core(s) used: %s\n",
            counter, want, nseen, counter == want ? "OK" : "MISMATCH");
}

#define SMPSCHED_TASKS 8
#define SMPSCHED_ITERS 1500000
static volatile long     smpsched_counter;
static volatile unsigned smpsched_coremask;
static volatile int      smpsched_done;
static void smpsched_worker(void) {
    for (long i = 0; i < SMPSCHED_ITERS; i++) {
        __atomic_add_fetch(&smpsched_counter, 1, __ATOMIC_SEQ_CST);
        if ((i & 8191) == 0) {
            int c = smp_current_cpu() & 31;
            __atomic_or_fetch(&smpsched_coremask, 1u << c, __ATOMIC_SEQ_CST);
        }
    }
    __atomic_add_fetch(&smpsched_done, 1, __ATOMIC_SEQ_CST);
}
static void smpsched_test(void) {
    kprintf("[smpschedtest] spawning %d ordinary (pin_core=-1) tasks via the GENERAL scheduler...\n", SMPSCHED_TASKS);
    smpsched_counter = 0; smpsched_coremask = 0; smpsched_done = 0;
    for (int i = 0; i < SMPSCHED_TASKS; i++)
        task_create(smpsched_worker, 0, 0);
    uint64_t deadline = timer_ms() + 30000;
    while (__atomic_load_n(&smpsched_done, __ATOMIC_SEQ_CST) < SMPSCHED_TASKS && timer_ms() < deadline)
        task_yield();
    long want = (long)SMPSCHED_TASKS * SMPSCHED_ITERS;
    int distinct = 0;
    for (unsigned m = smpsched_coremask; m; m &= m - 1) distinct++;
    int multi_ok = (smp_cpu_count <= 1) || (distinct > 1);
    kprintf("[smpschedtest] counter=%ld (want %ld), %d distinct core(s) used (mask=0x%x, %d online): %s\n",
            smpsched_counter, want, distinct, smpsched_coremask, smp_cpu_count,
            (smpsched_counter == want && smpsched_done == SMPSCHED_TASKS && multi_ok) ? "OK" : "FAIL");
}

static int jt_read(void *ctx, uint64_t lba, void *buf)        { (void)ctx; return ata_read((uint32_t)lba, 1, buf) < 0 ? -1 : 0; }
static int jt_write(void *ctx, uint64_t lba, const void *buf) { (void)ctx; return ata_write((uint32_t)lba, 1, (void *)buf) < 0 ? -1 : 0; }
static void jt_flush(void *ctx)                               { (void)ctx; ata_cache_flush(); }
#define JT_JSTART 130944u
#define JT_TGT0   131010u
static void journal_guest_test(void) {
    journal_t j; memset(&j, 0, sizeof j);
    j.read = jt_read; j.write = jt_write; j.flush = jt_flush;
    j.jstart = JT_JSTART; j.jlen = JRNL_MINLEN;
    uint8_t buf[512], got[512];
    int ok = 1;

    if (journal_format(&j) != 0) ok = 0;
    memset(buf, 0xA1, 512); ata_write(JT_TGT0, 1, buf); ata_write(JT_TGT0 + 1, 1, buf);
    journal_begin(&j);
    memset(buf, 0xB2, 512);
    journal_write(&j, JT_TGT0, buf); journal_write(&j, JT_TGT0 + 1, buf);
    int rc = journal_commit(&j);
    ata_cache_flush();
    ata_read(JT_TGT0,     1, got); int c0 = (got[0] == 0xB2 && got[511] == 0xB2);
    ata_read(JT_TGT0 + 1, 1, got); int c1 = (got[0] == 0xB2 && got[511] == 0xB2);
    int clean = (journal_recover(&j) == 0);

    memset(buf, 0xC3, 512); ata_write(JT_TGT0, 1, buf); ata_write(JT_TGT0 + 1, 1, buf);
    ata_cache_flush();
    j.dbg_crash = 1;
    journal_begin(&j);
    memset(buf, 0xD4, 512);
    journal_write(&j, JT_TGT0, buf); journal_write(&j, JT_TGT0 + 1, buf);
    int crc = journal_commit(&j);
    j.dbg_crash = 0;
    ata_cache_flush();
    ata_read(JT_TGT0, 1, got); int pre_old = (got[0] == 0xC3);
    int rep = journal_recover(&j);
    ata_cache_flush();
    ata_read(JT_TGT0,     1, got); int r0 = (got[0] == 0xD4 && got[511] == 0xD4);
    ata_read(JT_TGT0 + 1, 1, got); int r1 = (got[0] == 0xD4 && got[511] == 0xD4);
    int idem = (journal_recover(&j) == 0);

    if (!(rc == 0 && c0 && c1 && clean && crc == 2 && pre_old && rep == 1 && r0 && r1 && idem)) ok = 0;
    kprintf("[journalguest] commit rc=%d chk=%d,%d clean=%d | crash crc=%d preOLD=%d replay=%d new=%d,%d idem=%d: %s\n",
            rc, c0, c1, clean, crc, pre_old, rep, r0, r1, idem, ok ? "OK" : "FAIL");
}

static uint64_t g_boot_tsc0;
static inline uint64_t km_tsc(void) {
    uint32_t lo, hi; __asm__ volatile("rdtsc" : "=a"(lo), "=d"(hi));
    return ((uint64_t)hi << 32) | lo;
}

static const char *km_hypervisor(void) {
    static char sig[16];
    uint32_t a, b, c, d;
    __asm__ volatile("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(1u), "c"(0u));
    if (!((c >> 31) & 1)) return "BARE METAL (no hypervisor-present bit)";
    __asm__ volatile("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(0x40000000u), "c"(0u));
    if (a < 0x40000000u) return "a hypervisor that declines to name itself";
    for (int i = 0; i < 4; i++) {
        sig[i]     = (char)((b >> (i * 8)) & 0xff);
        sig[i + 4] = (char)((c >> (i * 8)) & 0xff);
        sig[i + 8] = (char)((d >> (i * 8)) & 0xff);
    }
    sig[12] = 0;
    if (sig[0] == 'T' && sig[1] == 'C' && sig[2] == 'G')
        return "QEMU TCG -- every guest instruction is EMULATED";
    if (sig[0] == 'K' && sig[1] == 'V' && sig[2] == 'M')
        return "KVM -- guest code runs NATIVE on the host CPU";
    return sig;
}
void kmain_budget(const char *when) {
    extern uint64_t g_idle_cycles;
    extern uint64_t g_pf_count, g_pf_cycles, g_pf_repaired;
    uint64_t wall = km_tsc() - g_boot_tsc0;
    int nc = smp_cpu_count > 0 ? smp_cpu_count : 1;
    uint64_t avail = wall * (uint64_t)nc;
    uint64_t idle = g_idle_cycles;
    uint64_t busy = avail > idle ? avail - idle : 0;

    uint64_t cmds = 0, sect = 0, hits = 0, cx = 0, chh = 0;
    ata_io_stats(&cmds, &sect, &hits, &cx, &chh);
    uint64_t ch = 0, ln = 0, sc = 0, cg = 0, cs = 0;
    fbcon_stats(&ch, &ln, &sc, &cg, &cs);
    uint64_t io = cx + chh, con = cg + cs, pf = g_pf_cycles;

    kprintf("\n[budget] %s\n", when);
    kprintf("[budget]   %lu Mcycles wall x %d cores = %lu Mcycles available, %lu idle, %lu BUSY\n",
            wall / 1000000, nc, avail / 1000000, idle / 1000000, busy / 1000000);
    kprintf("[budget]   these are ELAPSED sums and overlap each other and idle -- upper bounds,\n");
    kprintf("[budget]   not shares. The COUNTS are exact; reason from those.\n");
    kprintf("[budget]   disk     %7lu Mcycles elapsed   %lu commands (%lu by DMA), %lu sectors (%lu KiB), %lu cache hits\n",
            io / 1000000, cmds, ata_dma_commands(), sect, sect / 2, hits);
    if (cmds) kprintf("[budget]                                 %lu sectors per command -- 1 means every "
                      "multi-sector request is being shredded\n", sect / cmds);
    kprintf("[budget]   faults   %7lu Mcycles elapsed   %lu ring-3 faults, %lu repaired by demand paging\n",
            pf / 1000000, g_pf_count, g_pf_repaired);
    {   uint64_t maj = 0, min = 0, cow = 0, spur = 0, oth = 0;
        app_fault_kinds(&maj, &min, &cow, &spur, &oth);
        kprintf("[budget]     %8lu MAJOR   filled from a file (16-page readahead in front of them)\n", maj);
        kprintf("[budget]     %8lu MINOR   demand-zero anonymous: no readahead, no disk\n", min);
        kprintf("[budget]     %8lu COW     a write to a page inherited from a fork\n", cow);
        kprintf("[budget]     %8lu STALE   the PTE already allowed it: a stale TLB entry, invalidated and retried\n", spur);
        uint64_t named = maj + min + cow + spur;
        if (g_pf_count > named)
            kprintf("[budget]     %8lu UNCLASSIFIED -- faults the handler took that none of the above explains\n",
                    g_pf_count - named);
        {   extern uint64_t g_fsbase_repairs;
            if (g_fsbase_repairs)
                kprintf("[budget]     %8lu FS_BASE REPAIRS -- a thread found running with a ZERO TLS base\n"
                        "[budget]              against a good saved one, reloaded and retried. Each one is a\n"
                        "[budget]              crash that did not happen and a bug that is still unfound.\n",
                        g_fsbase_repairs);
        }
        if (cow > maj + min)
            kprintf("[budget]     COPY-ON-WRITE DOMINATES: the cost is fork, not the disk and not demand-zero\n");
    }
    {   const char *who = "?"; uint64_t tot = 0;
        uint64_t freeb = task_stack_low_water(&who, &tot);
        if (freeb && tot)
            kprintf("[budget]   kstack   %lu byte(s) free at the deepest sample, of %lu "
                    "(%lu%% used), in '%s'%s\n",
                    (unsigned long)freeb, (unsigned long)tot,
                    (unsigned long)((tot - freeb) * 100 / tot), who,
                    freeb < tot / 8 ? "  <-- UNDER 12% LEFT: an interrupt at that depth "
                                      "can write past the bottom" : "");
        {   extern unsigned long g_stack_samples, g_stack_offstack;
            kprintf("[budget]   kstack   from %lu on-stack sample(s), %lu discarded off-stack\n",
                    g_stack_samples, g_stack_offstack); } }
    {   extern unsigned long g_poll_naps, g_poll_nap_ms;
        {   extern unsigned long g_poll_yields;
            extern unsigned long g_poll_nap_real_ms;
            kprintf("[budget]   polling  %7lu thread-ms ASKED FOR across %lu naps, %lu ACTUALLY "
                    "SLEPT (the tick is 100 Hz, so a 1 ms nap lasts until the next one), plus "
                    "%lu yields, in poll/epoll (concurrent: NOT a share of the wall clock)\n",
                    g_poll_nap_ms, g_poll_naps, g_poll_nap_real_ms, g_poll_yields);
            {   extern unsigned long g_poll_nap_woken, g_poll_nap_expired, g_poll_nap_late_ms;
                kprintf("[budget]   polling  %7lu nap(s) ended because somebody WOKE them, %lu ran "
                        "their deadline out (%lu ms of that was overshoot past what they asked "
                        "for) -- only the woken ones had work waiting\n",
                        g_poll_nap_woken, g_poll_nap_expired, g_poll_nap_late_ms); }
        }
        {
            extern uint64_t net_udpq_dwell_ms(void), net_udpq_slow(void), net_udpq_stale(void);
            extern uint64_t net_rx_ring_dropped(void);
            kprintf("[budget]   udp rx   worst %lu ms between a datagram landing in our queue and "
                    "the guest taking it; %lu handed over late (>200 ms); %lu aged out with "
                    "nobody left to take them; %lu frame(s) DIED in our software RX ring with no "
                    "consumer draining it (the card dropped none of these -- we did)\n",
                    (unsigned long)net_udpq_dwell_ms(), (unsigned long)net_udpq_slow(),
                    (unsigned long)net_udpq_stale(), (unsigned long)net_rx_ring_dropped());
        }
        {   extern unsigned long g_lx_dispatch_cycles;
            unsigned long n = lx_syscalls_made();
            kprintf("[budget]   syscalls %7lu Mcycles of THREAD-TIME inside the Linux dispatcher "
                    "across %lu calls\n", g_lx_dispatch_cycles / 1000000, n);
            kprintf("[budget]            (elapsed, so it includes every block and overlaps itself "
                    "across threads -- NOT a per-call cost)\n");
        }
    }
    {   unsigned long ph = 0, pm = 0, pn = 0, pf2 = 0;
        ext2_path_cache_stats(&ph, &pm, &pn, &pf2);
        if (ph + pm + pn)
            kprintf("[budget]   paths    %lu resolutions served from cache (%lu of them NEGATIVE -- "
                    "a path known not to exist), %lu walked, %lu whole-cache flushes\n",
                    ph + pn, pn, pm, pf2);
    }
    kprintf("[budget]   console  %7lu Mcycles elapsed   %lu lines, %lu full-screen scrolls\n",
            con / 1000000, ln, sc);
    kprintf("[budget]   running under: %s\n", km_hypervisor());
    if (busy) {
        uint64_t named = io > pf ? io : pf;
        named += con;
        uint64_t npct = named * 100 / busy;
        if (npct > 100) npct = 100;
        uint64_t upct = 100 - npct;
        kprintf("[budget]   the largest NAMED cost is %lu Mcycles against %lu Mcycles busy: at most %lu%%\n",
                named / 1000000, busy / 1000000, npct);
        kprintf("[budget]   UNATTRIBUTED %lu Mcycles = %lu%% of busy -- %s\n",
                (busy - (named < busy ? named : busy)) / 1000000, upct,
                upct > 25 ? "THE BUDGET CANNOT SAY WHERE THAT WENT. Do not draw a "
                            "conclusion from it; go instrument it."
                          : "within tolerance: the named buckets do explain this boot.");
        {   uint64_t ipct = avail ? idle * 100 / avail : 0;
            kprintf("[budget]   SHAPE: %lu%% of core-time was IDLE, so this boot is %s\n", ipct,
                    ipct >= 60 ? "LATENCY-bound: making the named work cheaper cannot"
                               : "THROUGHPUT-bound: the named work is on the critical path");
            if (ipct >= 60)
                kprintf("[budget]          move the wall clock. Find what the critical path WAITS FOR.\n");
        }
        e1000_report();
    }
}

void kmain(uint64_t mb_info, uint64_t magic) {
    g_boot_tsc0 = km_tsc();
    console_init();

    if (magic == MULTIBOOT2_MAGIC)
        mb_info = mb2_to_mb1(mb_info);

    {
        struct multiboot_info *mbi = (struct multiboot_info *)(uintptr_t)mb_info;
        const char *cl = ((mbi->flags & (1u << 2)) && mbi->cmdline) ? (const char *)(uintptr_t)mbi->cmdline : "";
        if (cmdline_has(cl, "nonetdemo"))  g_nonetdemo = 1;
        if (cmdline_has(cl, "selftest"))   g_selftest = 1;
        if (cmdline_has(cl, "gdbstub"))    gdbstub_arm();
        if (cmdline_has(cl, "kstackover")) g_kstack_overflow_test = 1;
        if (cmdline_has(cl, "ustackover")) g_ustack_overflow_test = 1;
        if (cmdline_has(cl, "wxtest"))     g_wx_test = 1;
        if (cmdline_has(cl, "smeptest"))   g_smep_test = 1;
        if (cmdline_has(cl, "smpthreadtest")) g_smpthread_test = 1;
        if (cmdline_has(cl, "smpschedtest"))  g_smpsched_test = 1;
        if (cmdline_has(cl, "journalguest"))  g_journal_test = 1;
        if (cmdline_has(cl, "fatjournaltest")) g_fatjournal_test = 1;
        if (cmdline_has(cl, "nodma")) { extern int g_ata_dma_reads; g_ata_dma_reads = 0; }
        if (cmdline_has(cl, "nodmawrite")) { extern int g_ata_dma_writes; g_ata_dma_writes = 0; }
        if (cmdline_has(cl, "ffshot")) { g_lxabi_test = 1; g_ffshot = 1; }
        if (cmdline_has(cl, "ffdata")) g_ffdata = 1;
        if (cmdline_has(cl, "freepoison")) { extern int g_freepoison; g_freepoison = 1;
            kprintf("[boot] freepoison: every guest frame that becomes free is filled with "
                    "0xDEADF00DDEADF00D -- if the guest faults on that, we freed a page it still maps\n"); }
        if (cmdline_has(cl, "cowbatch")) { extern int g_cow_batch; g_cow_batch = 1;
            kprintf("[boot] cowbatch: M2102's batched COW free re-enabled -- this CORRUPTS the "
                    "guest on more than one core (M2106), for bisection only\n"); }
        if (cmdline_has(cl, "e2big")) g_e2big_test = 1;
        if (cmdline_has(cl, "e2pcwiden")) { extern int g_e2pc_widen; g_e2pc_widen = 1; }
        if (cmdline_has(cl, "e2pcracy")) { extern int g_e2pc_racy; g_e2pc_racy = 1; }
        if (cmdline_has(cl, "lxmapcmp")) { g_lxabi_test = 1; g_lxmapcmp = 1; }
        if (cmdline_has(cl, "e2pcrace")) g_e2pcrace_test = 1;
        if (cmdline_has(cl, "bcachesmall")) { extern int g_bcache_small; g_bcache_small = 1; }
        if (cmdline_has(cl, "faultvaddr")) { extern int g_fault_vaddr_test; g_fault_vaddr_test = 1; }
        if (cmdline_has(cl, "nopathcache")) g_e2_path_cache = 0;
        if (cmdline_has(cl, "noreadrun"))   g_e2_read_runs = 0;
        if (cmdline_has(cl, "diskbench")) g_diskbench = 1;
        if (cmdline_has(cl, "noflush")) { extern int g_ata_write_flush; g_ata_write_flush = 0; }
        if (cmdline_has(cl, "lxabitest"))  g_lxabi_test = 1;
        if (cmdline_has(cl, "lxfaulttest")) { g_lxabi_test = 1; g_lxfault_test = 1; }
        if (cmdline_has(cl, "noprobes"))   g_noprobes = 1;
        if (cmdline_has_word(cl, "probes")) g_force_probes = 1;
        if (cmdline_has(cl, "lxfulltest")) { g_lxabi_test = 1; g_lxfault_test = 1; g_lxfull_test = 1; }
        if (cmdline_has(cl, "lxtooltest")) { g_lxabi_test = 1; g_lxtool_test = 1; }
        if (cmdline_has(cl, "futextrace")) { extern int g_futex_trace; g_futex_trace = 1; }
        if (cmdline_has(cl, "lxout")) { extern int g_lx_out_log; g_lx_out_log = 1; }
        if (cmdline_has(cl, "lxnettrace")) g_net_trace = 1;
        if (cmdline_has(cl, "polltrace")) { extern int g_poll_trace; g_poll_trace = 1; }
        if (cmdline_has(cl, "vmaaudit"))   { extern int g_vma_audit; g_vma_audit = 1; }
        if (cmdline_has(cl, "lxstress"))   { g_lxabi_test = 1; g_lxstress = 1; }
        if (cmdline_has(cl, "lxcagetest")) { g_lxabi_test = 1; g_lxcage = 1; }
        if (cmdline_has(cl, "lxnodetest"))  { g_lxabi_test = 1; g_lxnode_test = 1; }
        if (cmdline_has(cl, "lxinettest")) { g_lxabi_test = 1; g_lxinet_test = 1; }
        if (cmdline_has(cl, "lxport"))     { g_lxabi_test = 1; g_lxport = 1; }
        if (cmdline_has(cl, "lxsigctx"))   { g_lxabi_test = 1; g_lxsigctx = 1; }
        if (cmdline_has(cl, "lxjava"))     { g_lxabi_test = 1; g_lxjava = 1; }
        if (cmdline_has(cl, "lxdrm"))      g_lxdrm = 1;
        if (cmdline_has(cl, "lxnvdrm"))    g_lxnvdrm = 1;
        if (cmdline_has(cl, "lxgl"))       g_lxgl = 1;
        if (cmdline_has(cl, "ffgpu"))    { extern int g_wl_drm_enable; g_wl_drm_enable = 1; }
        if (cmdline_has(cl, "lxdns"))      { g_lxabi_test = 1; g_lxdns = 1; }
        if (cmdline_has(cl, "wlraw"))      g_wlraw = 1;
        if (cmdline_has(cl, "fftest"))     { g_lxabi_test = 1; g_wltest = 1; g_fftest = 1; }
        if (cmdline_has(cl, "nvexec")) { extern int g_nv_exec; g_nv_exec = 1; }
        {   const char *q = cl;
            while (*q) {
                if (q[0]=='f'&&q[1]=='b'&&q[2]=='r'&&q[3]=='e'&&q[4]=='s'&&q[5]=='=') {
                    const char *v = q + 6; int w = 0, h = 0;
                    while (*v >= '0' && *v <= '9') w = w*10 + (*v++ - '0');
                    if (*v == 'x' || *v == 'X') {
                        v++;
                        while (*v >= '0' && *v <= '9') h = h*10 + (*v++ - '0');
                    }
                    if (w > 0 && h > 0) { g_fbres_w = w; g_fbres_h = h; }
                    break;
                }
                q++;
            }
        }
        if (cmdline_has(cl, "ffwl") || cmdline_has(cl, "ffshow") ||
            cmdline_has(cl, "ffnet") || cmdline_has(cl, "ffurl") ||
            cmdline_has(cl, "ffin") || cmdline_has(cl, "ffnav") || cmdline_has(cl, "gtksub")) {
            g_lxabi_test = 1; g_wltest = 1; g_ffwl = 1; g_ffshow = 1; g_noprobes = 1;
        }
        if (cmdline_has(cl, "ffalone")) g_wltest = 0;
        if (cmdline_has(cl, "ffurl")) g_ffurl = 1;
        if (cmdline_has(cl, "ffptroot")) { extern int g_ptr_focus_root; g_ptr_focus_root = 1; }
        if (cmdline_has(cl, "ffe10s")) g_ffe10s = 1;
        if (cmdline_has(cl, "ffnowr")) g_ffnowr = 1;
        if (cmdline_has(cl, "wlmt")) g_wlmt = 1;
        if (cmdline_has(cl, "gtksub")) { g_lxgtk3 = 1; g_gtksub = 1; }
        if (cmdline_has(cl, "lxgtk3")) g_lxgtk3 = 1;
        if (cmdline_has(cl, "lxgtk")) g_lxgtk = 1;
        if (cmdline_has(cl, "ffnet"))      g_ffnet = 1;
        if (cmdline_has(cl, "ffimsimple")) g_ffimsimple = 1;
        if (cmdline_has(cl, "ffimlog"))    g_ffimlog = 1;
        if (cmdline_has(cl, "ffin"))       g_ffin = 1;
        if (cmdline_has(cl, "ffnav"))      g_ffnav = 1;
        if (cmdline_has(cl, "ffhold"))     { g_lxabi_test = 1; g_wltest = 1; g_ffwl = 1;
                                             g_ffshow = 0; }
        if (cmdline_has(cl, "lxdesktop")) { g_lxabi_test = 1; g_lxdesktop = 1; }
        if (cmdline_has(cl, "ffmozlog"))   g_ffmozlog = 1;
        if (cmdline_has(cl, "ffgl"))     { g_ffgl = 1; extern int g_lx_out_log; g_lx_out_log = 1; }
        if (cmdline_has(cl, "ffshot"))     { g_lxabi_test = 1; g_ffshot = 1; }
        if (cmdline_has(cl, "wlverbose")) { g_wl_verbose = 1; g_unix_verbose = 1; }
        if (cmdline_has(cl, "wltest"))     { g_lxabi_test = 1; g_wltest = 1; }
        if (cmdline_has(cl, "lxclaudetest")) { g_lxabi_test = 1; g_lxclaude_test = 1; }
        if (cmdline_has(cl, "termtest")) g_termtest = 1;
        if (cmdline_has(cl, "lxhist")) { g_lxhist = 1; extern int g_lx_syshist; g_lx_syshist = 1; }
        if (cmdline_has(cl, "lxkeys")) { extern int g_lx_keytrace; g_lx_keytrace = 1; }
        if (cmdline_has(cl, "lxnojit"))  g_lx_env_cmdline[0] = "BUN_JSC_useJIT=0";
        if (cmdline_has(cl, "lxnogc"))   g_lx_env_cmdline[1] = "BUN_JSC_useConcurrentGC=0";
        if (cmdline_has(cl, "lxnogen"))  g_lx_env_cmdline[2] = "BUN_JSC_useGenerationalGC=0";
        if (cmdline_has(cl, "glverbose")) {
            g_lx_env_cmdline[3] = "EGL_LOG_LEVEL=debug";
            g_lx_env_cmdline[4] = "MESA_DEBUG=1";
            g_lx_env_cmdline[5] = "LIBGL_DEBUG=verbose";
        }
        if (cmdline_has(cl, "lxbash")) { g_lxabi_test = 1; g_lxask = 1; g_lxbash = 1; g_noprobes = 1; }
        if (cmdline_has(cl, "ffnavlog")) g_ffnavlog = 1;
        if (cmdline_has(cl, "wlspy")) g_wlspy = 1;
        if (cmdline_has(cl, "lxedit")) { g_lxabi_test = 1; g_lxask = 1; g_lxedit = 1;  g_noprobes = 1;}
        if (cmdline_has(cl, "lxask")) { g_lxabi_test = 1; g_lxask = 1;
                                        extern int g_lx_out_log; g_lx_out_log = 1;  g_noprobes = 1;}
        if (g_force_probes) g_noprobes = 0;
        if (cmdline_has(cl, "lxbuildtest")) { g_lxabi_test = 1; g_lxbuild_test = 1; }
        if (cmdline_has(cl, "lxgcctest"))  { g_lxabi_test = 1; g_lxgcc_test = 1; }
        if (cmdline_has(cl, "lxmmaptrace")) g_lx_mmap_trace = 1;
        if (cmdline_has(cl, "lxsystrace")) g_lxtrace_make = 1;
        if (cmdline_has(cl, "netcon"))     g_netcon = 1;
        if (cmdline_has(cl, "nodisk"))     g_nodisk = 1;
        if (cmdline_has(cl, "watchdog"))   g_watchdog = 1;
        if (cmdline_has(cl, "wdhang"))     g_wdhang = 1;
    }
    vga_set_color(VGA_LIGHT_CYAN, VGA_BLACK);
    kprintf("OS-DEV  -  x86_64 kernel\n");
    vga_set_color(VGA_LIGHT_GREY, VGA_BLACK);
    kprintf("========================\n\n");

    gdt_init();
    interrupts_init();
    linux_abi_init_this_cpu();
    fpu_init();
    { extern void fpu_xsave_arm(void); fpu_xsave_arm(); }
    cpu_harden();
    timer_init();
    keyboard_init();
    interrupts_enable();
    timer_calibrate_tsc();
    serial_enable_rx_irq();
    pmm_init(mb_info);
    vmm_init();
    kheap_init();
    acpi_init();
    hpet_init();
    smp_init();
    ioapic_init();
    if (ioapic_present()) {
        irq_route_ioapic(0);
        irq_route_ioapic(1);
        irq_route_ioapic(4);
        kprintf("[ ok ] ISA IRQs 0 (PIT), 1 (keyboard), 4 (serial) routed via the I/O APIC "
                "(off the 8259 PIC; GSI + polarity/trigger from the ACPI MADT).\n\n");
    }

    if (g_watchdog)
        watchdog_enable(20);
    if (g_wdhang) { kprintf("[wdhang] wedging the CPU to test the watchdog...\n"); for (;;) __asm__ volatile("cli; hlt"); }

    if (gdbstub_armed()) {
        kprintf("[gdbstub] waiting for gdb on COM2 (target remote :PORT); 'continue' resumes boot\n");
        __asm__ volatile("int3");
    }

    random_init();
    vdso_init();

    {
        extern char _kimage_start[], _kimage_end[];
        measure_init();
        measure_extend(PCR_KERNEL, _kimage_start, (uint64_t)(_kimage_end - _kimage_start), "kernel");
    }

    vmm_harden_kernel();
    kstack_selftest();

    sched_init();

    {
        struct multiboot_info *fbi = (struct multiboot_info *)(uintptr_t)mb_info;
        if ((fbi->flags & MULTIBOOT_FLAG_FB) && fbi->framebuffer_type == 1 &&
            fb_init_mb(fbi->framebuffer_addr, (int)fbi->framebuffer_width,
                       (int)fbi->framebuffer_height, (int)fbi->framebuffer_pitch,
                       fbi->framebuffer_bpp) == 0)
            kprintf("[ ok ] Multiboot framebuffer %ux%u %u-bpp @ %p -- bare-metal graphics path\n",
                    fbi->framebuffer_width, fbi->framebuffer_height, fbi->framebuffer_bpp,
                    (void *)(uintptr_t)fbi->framebuffer_addr);
    }

    if (fbcon_init() == 0) {
        console_enable_gfx();
        vga_set_color(VGA_LIGHT_CYAN, VGA_BLACK);
    }

    kprintf("OS-DEV  -  x86_64 kernel  (graphical console)\n");
    kprintf("=============================================\n\n");
    smp_tlb_shootdown_selftest();
    kprintf("[ ok ] full bring-up complete (%lu MiB RAM).\n\n",
            pmm_total_bytes() / (1024 * 1024));

    if (g_kstack_overflow_test)
        task_create(kstack_overflow_task, 0, 0);
    if (g_ustack_overflow_test)
        app_spawn_named_arg("crash", "stack");
    if (g_wx_test)
        wx_test();
    if (g_smep_test)
        smep_test();
    if (g_smpthread_test)
        smpthread_test();
    if (g_smpsched_test)
        smpsched_test();
    if (g_journal_test)
        journal_guest_test();

    preemption_demo();
    isolation_demo();

    kprintf("[ ok ] PCI devices on the bus:\n");
    pci_enumerate();
    kprintf("\n");

    nvgpu_init();

    audio_init();
    kprintf("[ ok ] audio output: %s\n", audio_name());
    hda_selftest();

    virtio_net_init();
    virtio_net_selftest();

    bpf_jit_selftest();

    if (!g_netcon) {
        int nr = nic_init();
        int leased = (nr == 0) && (net_dhcp() == 0);
        const uint8_t *bip = net_ip();
        kprintf("[net] %s up, IP = %u.%u.%u.%u (%s)\n",
                nr == 0 ? nic_name() : "no NIC",
                bip[0], bip[1], bip[2], bip[3],
                leased ? "DHCP" : "no lease -- SLIRP default, only valid under QEMU user-mode");
    }
    if (nic_name() && nic_name()[0])
        task_create_stack(net_rx_service, 0, 0, 64 * 1024);
    if (!g_netcon && !g_nonetdemo)
        task_create_stack(net_demo, 0, 0, 512 * 1024);
    else if (g_nonetdemo) {
        int nr = nic_init();
        kprintf("[net] boot network self-test skipped (-append nonetdemo); NIC %s\n\n",
                nr == 0 ? "initialised" : "absent");
    }

    if (g_netcon)
        task_create_stack(netcon_task, 0, 0, 64 * 1024);

    { extern void bcache_init(void); bcache_init(); }

    virtio_blk_init();

    virtio_gpu_init();

    if (g_lxabi_test) {
        if (g_noprobes) goto probes_done;
        kprintf("[lxabi] launching the zero-fill/COW probe...\n");
        {   int zrc = app_run_linux_sync("/disk2/lxzero", 0, 0, 180000);
            kprintf("[lxabi] LXZERO exit -> %d\n", zrc); }
        kprintf("[lxabi] launching the PROT_NONE probe...\n");
        {   int nrc = app_run_linux_sync("/disk2/lxnone", 0, 0, 120000);
            kprintf("[lxabi] LXNONE exit -> %d\n", nrc); }
        kprintf("[lxabi] launching the signal-context probe...\n");
        {   int scrc = app_run_linux_sync("/disk2/lxsigctx", 0, 0, 120000);
            kprintf("[lxabi] LXSIGCTX exit -> %d\n", scrc); }
        kprintf("[lxabi] launching the mprotect-over-COW probe...\n");
        {   int cprc = app_run_linux_sync("/disk2/lxcowprot", 0, 0, 120000);
            kprintf("[lxabi] LXCOWPROT exit -> %d\n", cprc); }
        kprintf("[lxabi] launching the stack-bounds probe...\n");
        {   int strc2 = app_run_linux_sync("/disk2/lxstack", 0, 0, 120000);
            kprintf("[lxabi] LXSTACK exit -> %d\n", strc2); }
        kprintf("[lxabi] launching the per-thread signal probe...\n");
        {   int tsrc = app_run_linux_sync("/disk2/lxtsig", 0, 0, 180000);
            kprintf("[lxabi] LXTSIG exit -> %d\n", tsrc); }
        kprintf("[lxabi] launching the per-thread TLS probe...\n");
        {   int tlrc = app_run_linux_sync("/disk2/lxtls", 0, 0, 180000);
            kprintf("[lxabi] LXTLS exit -> %d\n", tlrc); }
        kprintf("[lxabi] launching the record-lock probe...\n");
        {   int lkrc = app_run_linux_sync("/disk2/lxlock", 0, 0, 120000);
            kprintf("[lxabi] LXLOCK exit -> %d\n", lkrc); }
        kprintf("[lxabi] launching the readable-byte-count probe...\n");
        {   int nrrc = app_run_linux_sync("/disk2/lxnread", 0, 0, 120000);
            kprintf("[lxabi] LXNREAD exit -> %d\n", nrrc); }
        kprintf("[lxabi] launching the madvise purge probe...\n");
        {   int mvrc = app_run_linux_sync("/disk2/lxmadv", 0, 0, 120000);
            kprintf("[lxabi] LXMADV exit -> %d\n", mvrc); }
        kprintf("[lxabi] launching the sendmsg/recvmsg errno probe...\n");
        {   int mgrc = app_run_linux_sync("/disk2/lxmsg", 0, 0, 120000);
            kprintf("[lxabi] LXMSG exit -> %d\n", mgrc); }
        kprintf("[lxabi] launching the 120-thread TLS probe...\n");
        {   int tmrc = app_run_linux_sync("/disk2/lxtlsmany", 0, 0, 600000);
            kprintf("[lxabi] LXTLSMANY exit -> %d\n", tmrc); }
        kprintf("[lxabi] launching the socket-option probe...\n");
        {   int sorc = app_run_linux_sync("/disk2/lxsockopt", 0, 0, 120000);
            kprintf("[lxabi] LXSOCKOPT exit -> %d\n", sorc); }
        kprintf("[lxabi] launching the concurrent-COW probe...\n");
        {   int cwrc = app_run_linux_sync("/disk2/lxcow", 0, 0, 300000);
            kprintf("[lxabi] LXCOW exit -> %d\n", cwrc); }
        kprintf("[lxabi] launching the ld.so relocation probe...\n");
        {   int rrc = app_run_linux_sync("/disk2/lxrelo", 0, 0, 120000);
            kprintf("[lxabi] LXRELO exit -> %d\n", rrc); }
        kprintf("[lxabi] launching the edit-tool write-path probe...\n");
        {   static const char *av_w[] = { "/src" };
            int wrc = app_run_linux_sync("/disk2/lxwrite", av_w, 1, 120000);
            kprintf("[lxabi] LXWRITE exit -> %d\n", wrc); }
        kprintf("[lxabi] launching the private-file-mapping probe...\n");
        {   int pvrc = app_run_linux_sync("/disk2/lxpriv", 0, 0, 180000);
            kprintf("[lxabi] LXPRIV exit -> %d\n", pvrc); }
        if (g_lxmapcmp) {
            kprintf("[lxabi] comparing whole mapped libraries against their files...\n");
            int mcrc = app_run_linux_sync("/disk2/lxmapcmp", 0, 0, 900000);
            kprintf("[lxabi] LXMAPCMP exit -> %d\n", mcrc);
        }
        probes_done:
        if (g_lxstress) {
            kprintf("[lxabi] STRESS: mmap/thread/futex/signal churn...\n");
            int strc = app_run_linux_sync("/disk2/lxstress", 0, 0, 900000);
            kprintf("[lxabi] LXSTRESS exit -> %d\n", strc);
        }
        {
            struct statx rs;
            if (vfs_stat("/disk2", &rs) == 0)
                kprintf("[lxabi] root /disk2: mode 0%x size %lu (dir=%d)\n",
                        (unsigned)rs.stx_mode, (unsigned long)rs.stx_size,
                        (rs.stx_mode & 0170000u) == 0040000u);
            else
                kprintf("[lxabi] root /disk2: vfs_stat FAILED -- a Linux process cannot stat its own cwd\n");
        }
        vfs_mkdir("/disk2/root");
        vfs_mkdir("/disk2/root/.config");
        vfs_mkdir("/disk2/root/.cache");
        vfs_mkdir("/disk2/root/.local");
        vfs_mkdir("/disk2/root/.local/share");
        vfs_mkdir("/disk2/etc");
        { const char *h = "127.0.0.1\tlocalhost\n::1\tlocalhost\n";
          unsigned long hl = 0; while (h[hl]) hl++;
          vfs_write("/disk2/etc/hosts", h, hl); }
        { const char *h = "multi on\n";
          unsigned long hl = 0; while (h[hl]) hl++;
          vfs_write("/disk2/etc/host.conf", h, hl); }
        vfs_mkdir("/disk2/tmp/firefox");
        vfs_mkdir("/disk2/root/.mozilla");
        vfs_mkdir("/disk2/root/.mozilla/firefox");
        vfs_mkdir("/disk2/root/.cache/mozilla");
        vfs_mkdir("/disk2/root/.cache/mozilla/firefox");
        vfs_mkdir("/disk2/root/.claude");
        vfs_mkdir("/disk2/root/.claude/telemetry");
        vfs_mkdir("/disk2/root/.claude/plugins");
        vfs_mkdir("/disk2/root/.claude/projects");
        vfs_mkdir("/disk2/root/.claude/statsig");
        vfs_mkdir("/disk2/root/.claude/todos");
        vfs_mkdir("/disk2/root/.claude/backups");
        vfs_mkdir("/disk2/root/.claude/skills");
        vfs_mkdir("/disk2/root/.claude/plugins/cache");
        vfs_mkdir("/disk2/root/.claude/plans");
        vfs_mkdir("/disk2/root/.claude/sessions");
        vfs_mkdir("/disk2/root/.claude/shell-snapshots");
        vfs_mkdir("/disk2/tmp");
        vfs_mkdir("/disk2/root/.cache/fontconfig");
        vfs_mkdir("/disk2/var");
        vfs_mkdir("/disk2/var/cache");
        vfs_mkdir("/disk2/var/cache/fontconfig");
        vfs_mkdir("/disk2/var/lib");
        vfs_mkdir("/disk2/var/lib/dbus");
        vfs_mkdir("/disk2/etc");
        { const char *mid = "05de05de05de05de05de05de05de05de\n";
          unsigned long ml = 0; while (mid[ml]) ml++;
          vfs_write("/disk2/etc/machine-id", mid, ml);
          vfs_write("/disk2/var/lib/dbus/machine-id", mid, ml); }
        {
            const uint8_t *ns = net_dns();
 if (ns && (ns[0] | ns[1] | ns[2] | ns[3])) {
                char rc_buf[256]; int n = 0;
                const char *pfx = "nameserver ";
                for (int i = 0; pfx[i]; i++) rc_buf[n++] = pfx[i];
                for (int o = 0; o < 4; o++) {
                    int v = ns[o];
                    if (v >= 100) rc_buf[n++] = (char)('0' + v / 100);
                    if (v >= 10)  rc_buf[n++] = (char)('0' + (v / 10) % 10);
                    rc_buf[n++] = (char)('0' + v % 10);
                    rc_buf[n++] = (o == 3) ? '\n' : '.';
                }
                {   const char *fb = "nameserver 8.8.8.8\n";
                    for (int i = 0; fb[i]; i++) rc_buf[n++] = fb[i]; }
                const char *opts = "options timeout:2 attempts:5 single-request\n";
                for (int i = 0; opts[i]; i++) rc_buf[n++] = opts[i];
                rc_buf[n] = 0;
                vfs_mkdir("/disk2/etc");
                if (vfs_write("/disk2/etc/resolv.conf", rc_buf, (unsigned long)n) >= 0)
                    kprintf("[lxabi] /etc/resolv.conf -> %d bytes, nameserver %u.%u.%u.%u (%s) "
                            "+ fallback 8.8.8.8, timeout:2 attempts:5\n", n,
                            ns[0], ns[1], ns[2], ns[3],
                            net_have_lease() ? "from the DHCP lease"
                                             : "the compiled-in SLIRP default -- NO DHCP LEASE, so this "
                                               "only resolves under QEMU user-mode networking");
                else
                    kprintf("[lxabi] could not write /etc/resolv.conf -- getaddrinfo will report EAI_AGAIN\n");
            } else {
                kprintf("[lxabi] no DNS server in the lease; getaddrinfo will report EAI_AGAIN\n");
            }
        }
        if (g_lxdesktop) {
            kprintf("[lxabi] Linux environment ready; skipping the test suite (lxdesktop)\n");
            goto lx_env_ready;
        }
        kprintf("[lxabi] launching a host-built static-PIE Linux binary from /disk2...\n");
        if (app_spawn_linux_from_file("/disk2/hellofree") < 0)
            kprintf("[FAIL] lxabi: could not load /disk2/hellofree\n");
        kprintf("[lxabi] launching the root-directory probe...\n");
        int cwdrc = app_run_linux_sync("/disk2/lxcwd", 0, 0, 60000);
        kprintf("[lxabi] LXCWD exit -> %d\n", cwdrc);
        kprintf("[lxabi] launching the reserve/align/trim (pointer cage) probe...\n");
        int cagerc = app_run_linux_sync("/disk2/lxcage", 0, 0, 120000);
        kprintf("[lxabi] LXCAGE exit -> %d\n", cagerc);
        kprintf("[lxabi] launching the anonymous-shared-file probe...\n");
        int anonrc = app_run_linux_sync("/disk2/lxanon", 0, 0, 60000);
        kprintf("[lxabi] LXANON exit -> %d\n", anonrc);
        kprintf("[lxabi] launching the vector-ISA probe...\n");
        int isarc = app_run_linux_sync("/disk2/lxisa", 0, 0, 60000);
        kprintf("[lxabi] LXISA exit -> %d\n", isarc);
        kprintf("[lxabi] launching the non-blocking-pipe probe...\n");
        int nbrc = app_run_linux_sync("/disk2/lxnbpipe", 0, 0, 60000);
        kprintf("[lxabi] LXNB exit -> %d\n", nbrc);
        kprintf("[lxabi] launching the POLLOUT-honesty probe...\n");
        int porc = app_run_linux_sync("/disk2/lxpollout", 0, 0, 60000);
        kprintf("[lxabi] LXPOLLOUT exit -> %d\n", porc);
        kprintf("[lxabi] launching the pty probe...\n");
        int ptrc = app_run_linux_sync("/disk2/lxpty", 0, 0, 60000);
        kprintf("[lxabi] LXPTY exit -> %d\n", ptrc);
        kprintf("[lxabi] launching the shared-mapping-across-fork probe...\n");
        int shrc = app_run_linux_sync("/disk2/lxshcow", 0, 0, 60000);
        kprintf("[lxabi] LXSHCOW exit -> %d\n", shrc);
        if (g_lxcage) {
            kprintf("[lxabi] launching the EXACT-ARGUMENTS cage probe...\n");
            int c3 = app_run_linux_sync("/disk2/lxcage3", 0, 0, 120000);
            kprintf("[lxabi] LXCAGE3 exit -> %d\n", c3);
        }
        if (g_lxcage) {
            kprintf("[lxabi] launching the pointer-cage probe...\n");
            int gcrc = app_run_linux_sync("/disk2/lxgcage", 0, 0, 120000);
            kprintf("[lxabi] LXGCAGE exit -> %d\n", gcrc);
        }
        kprintf("[lxabi] launching the subprocess-lifecycle probe...\n");
        int wrc = app_run_linux_sync("/disk2/lxwait", 0, 0, 120000);
        kprintf("[lxabi] LXWAIT exit -> %d\n", wrc);
        kprintf("[lxabi] launching the edge-triggered epoll probe...\n");
        int erc = app_run_linux_sync("/disk2/lxepoll", 0, 0, 90000);
        kprintf("[lxabi] LXEPOLL exit -> %d\n", erc);
        kprintf("[lxabi] launching the long-filename round-trip probe...\n");
        int lnrc = app_run_linux_sync("/disk2/lxlongname", 0, 0, 90000);
        kprintf("[lxabi] LXLONGNAME exit -> %d\n", lnrc);
        kprintf("[lxabi] launching the signal-disposition probe...\n");
        int sgrc = app_run_linux_sync("/disk2/lxsig", 0, 0, 90000);
        kprintf("[lxabi] LXSIG exit -> %d\n", sgrc);
        kprintf("[lxabi] launching the futex-across-a-COW-break probe...\n");
        int furc = app_run_linux_sync("/disk2/lxfutex", 0, 0, 120000);
        kprintf("[lxabi] LXFUTEX exit -> %d\n", furc);
        kprintf("[lxabi] launching the absolute-deadline probe...\n");
        int trc = app_run_linux_sync("/disk2/lxtime", 0, 0, 90000);
        kprintf("[lxabi] LXTIME exit -> %d\n", trc);
        if (g_lxfault_test) {
            kprintf("[lxabi] launching a binary expected to FAULT (M1941 regression)...\n");
            app_spawn_linux_from_file(g_lxfull_test ? "/disk2/hellolibc" : "/disk2/lxfault");
        }
        if (g_lxfull_test) {
            kprintf("[lxabi] launching a glibc file-I/O binary...\n");
            app_spawn_linux_from_file("/disk2/lxfileio");
            kprintf("[lxabi] launching the fork/execve/pipe demo...\n");
            app_spawn_linux_from_file_arg("/disk2/lxbox", "pipe");
            kprintf("[lxabi] launching the MAP_FIXED mmap test...\n");
            app_spawn_linux_from_file("/disk2/lxmmap");
            kprintf("[lxabi] launching the file-backed mmap (offset) test...\n");
            app_spawn_linux_from_file("/disk2/lxfmap");
            kprintf("[lxabi] launching the big-mmap VMA overlap test...\n");
            app_spawn_linux_from_file("/disk2/lxvmagap");
            kprintf("[lxabi] launching a NON-PIE (ET_EXEC) binary...\n");
            int nprc = app_run_linux_sync("/disk2/lxnopie", 0, 0, 120000);
            kprintf("[lxabi] LXNOPIE exit -> %d\n", nprc);
            kprintf("[lxabi] launching the memfd + SCM_RIGHTS test...\n");
            int scmrc = app_run_linux_sync("/disk2/lxscm", 0, 0, 120000);
            kprintf("[lxabi] LXSCM exit -> %d\n", scmrc);
            kprintf("[lxabi] launching the memfd OWNERSHIP test...\n");
            int mfrc = app_run_linux_sync("/disk2/lxmemfd", 0, 0, 120000);
            kprintf("[lxabi] LXMEMFD exit -> %d\n", mfrc);
            kprintf("[lxabi] launching a NON-PIE DYNAMIC binary...\n");
            int ndrc = app_run_linux_sync("/disk2/lxnopiedyn", 0, 0, 120000);
            kprintf("[lxabi] LXNOPIEDYN exit -> %d\n", ndrc);
            kprintf("[lxabi] launching a DYNAMICALLY-LINKED binary...\n");
            app_spawn_linux_from_file("/disk2/lxdyn");
            kprintf("[lxabi] launching a REAL PTHREADS binary...\n");
            if (g_lxtrace_make) g_lx_systrace = 1;
            int trc = app_run_linux_sync("/disk2/lxthread", 0, 0, 120000);
            g_lx_systrace = 0;
            kprintf("[lxabi] LXTHREAD exit -> %d\n", trc);
            kprintf("[lxabi] TLB shootdowns performed: %lu\n", vmm_tlb_shootdown_count());
        }
        if (g_wltest) {
            vfs_mkdir("/disk2/run");
            wl_selftest();
            if (wl_compositor_init() == 0) {
                task_create_stack(wl_server_task, 0, 0, 256 * 1024);
                if (g_wlraw) {
                    kprintf("[wl] raw handshake client...\n");
                    app_run_linux_sync("/disk2/lxwlraw", 0, 0, 60000);
                }
                kprintf("[wl] spawning a real libwayland client...\n");
                if (g_wlmt) {
                    static const char *av_mt[] = { "--mtread" };
                    app_spawn_linux_from_file_argv("/disk2/lxwl", av_mt, 1);
                } else
                app_spawn_linux_from_file("/disk2/lxwl");
                for (int t = 0; t < 6000; t++) {
                    task_sleep_ms(10);
                    if (wl_commits() > 0 && t > 60) break;
                }
                if (g_ffwl) {
                    { extern void wl_page_watch(uint32_t argb); wl_page_watch(0x101820); }
                    {   static const char *av_small[] = { "--small", "65536" };
                        int src = app_run_linux_sync("/disk2/lxmapcmp", av_small, 2, 60000);
                        kprintf("[ff] static-input check -> %d (0 = ffpage.html and the prefs "
                                "are byte-identical to the host's copies)\n", src); }
                    static const char *av_fw[] = { "--no-remote", "--new-instance",
                                                   "file:///ffpage.html" };
                    static const char *av_fi[] = { "--no-remote", "--new-instance",
                                                   "file:///ffinput.html" };
                    static const char *av_nv[] = { "--no-remote", "--new-instance",
                                                   "file:///ffnav.html" };
                    static const char *av_fd[] = { "--no-remote", "--new-instance",
                                                   "data:text/html,<body%20style%3D%22background%3A%23101820%22>"
                                                   "<h1%20style%3D%22color%3A%234fd1c5%22>OS-DEV</h1>" };
                    static const char *av_fn[] = { "--no-remote", "--new-instance",
                                                   "http://example.com/" };
                    static char urlbuf[2048];
                    const char *av_uf[2 + FF_MAXTABS];
                    int have_url = 0, nurl = 0;
                    if (g_ffurl) {
                        long un = vfs_pread("/disk2/ffurl.txt", urlbuf, sizeof urlbuf - 1, 0);
                        if (un > 0) {
                            urlbuf[un] = 0;
                            av_uf[0] = "--no-remote"; av_uf[1] = "--new-instance";
                            for (long k = 0; k < un && nurl < FF_MAXTABS; ) {
                                while (k < un && (unsigned char)urlbuf[k] < 0x20) urlbuf[k++] = 0;
                                if (k >= un) break;
                                av_uf[2 + nurl++] = &urlbuf[k];
                                while (k < un && (unsigned char)urlbuf[k] >= 0x20) k++;
                            }
                            if (nurl > 0) {
                                have_url = 1;
                                int is_tls = urlbuf[0]=='h'&&urlbuf[1]=='t'&&urlbuf[2]=='t'&&
                                             urlbuf[3]=='p'&&urlbuf[4]=='s';
                                kprintf("[ff] %d URL(s) from /disk2/ffurl.txt -> %d tab(s); "
                                        "first is %d chars, %s\n", nurl, nurl,
                                        (int)__builtin_strlen(urlbuf),
                                        is_tls ? "https" : "not https");
                            }
                        }
                        if (!have_url)
                            kprintf("[ff] -append ffurl given but /disk2/ffurl.txt is missing or empty "
                                    "-- put the address in ./ffurl.txt and rebuild build/ext2.img\n");
                    }
                    int av_use_n = have_url ? 2 + nurl : 3;
                    const char **av_use = have_url ? av_uf
                                        : (g_ffnav ? av_nv
                                        : (g_ffin ? av_fi
                                        : (g_ffnet ? av_fn : (g_ffdata ? av_fd : av_fw))));
                    if (g_ffmozlog) {
                        app_set_next_env("G_MESSAGES_DEBUG=all");
                        app_set_next_env("GIO_USE_VFS=local");
                    }
                    if (g_ffgl) {
                        app_set_next_env("MOZ_LOG=timestamp,sync,DocumentChannel:5,GLContext:5,WebGL:5");
                    }
                    if (g_ffnavlog)
                        app_set_next_env("MOZ_LOG=timestamp,sync,DocumentChannel:5,Widget:5,nsWindow:5");

                    if (g_wlspy) app_set_next_env("WAYLAND_DEBUG=1");
                    if (g_ffimsimple) {
                        app_set_next_env("GTK_IM_MODULE=gtk-im-context-simple");
                        app_set_next_env("XMODIFIERS=@im=none");
                        kprintf("[ff] GTK_IM_MODULE forced to gtk-im-context-simple\n");
                    }
                    if (g_ffimlog)
                        app_set_next_env("MOZ_LOG=timestamp,sync,IMEHandler:5,KeyboardHandler:5,Widget:5");
                    if (!g_ffe10s) app_set_next_env("MOZ_FORCE_DISABLE_E10S=1");
                    if (g_ffnowr) {
                        app_set_next_env("MOZ_WEBRENDER=0");
                        app_set_next_env("MOZ_ACCELERATED=0");
                    }
                    app_set_next_env("MOZ_DISABLE_CONTENT_SANDBOX=1");
                    unsigned long madv0  = app_madv_unaligned();
                    unsigned long mprot0 = app_mprot_unaligned();
                    unsigned long trunc0 = lx_path_truncations();
                    kprintf("[ff] spawning FIREFOX against our compositor "
                            "(content in the PARENT process: MOZ_FORCE_DISABLE_E10S)...\n");
                    int spid;
                    if (g_lxgtk3) {
                        static const char *av_sub[] = { "--subsurface" };
                        if (g_gtksub) {
                            kprintf("[ff] spawning the GTK3 control WITH Gecko's "
                                    "empty-input-region subsurface in front of it\n");
                            spid = app_spawn_linux_from_file_argv("/disk2/lxgtk3", av_sub, 1);
                        } else {
                            kprintf("[ff] spawning the GTK3 control instead of Firefox\n");
                            spid = app_spawn_linux_from_file("/disk2/lxgtk3");
                        }
                    } else if (g_lxgtk) {
                        static const char *av_z[] = { "--info", "--text=OSDEV-GTK-CLICK-ME" };
                        kprintf("[ff] spawning ZENITY (GTK) instead of Firefox: the same toolkit, "
                                "seconds instead of minutes\n");
                        spid = app_spawn_linux_from_file_argv("/disk2/usr/bin/zenity", av_z, 2);
                    } else {
                        spid = app_spawn_linux_from_file_argv("/disk2/usr/lib64/firefox/firefox", av_use, av_use_n);
                    }
                    kprintf("[ff] firefox rc %d pid %d\n", spid, app_last_spawn_pid());
                    if (g_lxdns) {
                        static const char *av_dl[] = { "6", "400", "60" };
                        int dpid = app_spawn_linux_from_file_argv("/disk2/lxdns", av_dl, 3);
                        g_lxdns_spawned = 1;
                        kprintf("[lxabi] lxdns spawned ALONGSIDE the browser (6 threads x 400 "
                                "lookups): rc %d pid %d\n", dpid, app_last_spawn_pid());
                    }
                    if (g_ffshow) {
                        kprintf("[ff] ffshow: Firefox is starting; handing the framebuffer to the "
                                "desktop NOW. Its window appears when it commits its first frame; "
                                "the page probe keeps reporting on the serial log.\n");
                        task_create_stack(ffshow_watch_task, 0, 0, 64 * 1024);
                    } else {
                        int fpid = app_last_spawn_pid();
                        unsigned long prev = lx_syscalls_made();
                        {   unsigned long ps = lx_syscalls_made();
                            extern uint64_t g_pf_count;
                            uint64_t pf0 = g_pf_count;
                            for (int q = 0; q < 90; q++) {
                                task_sleep_ms(1000);
                                unsigned long ns = lx_syscalls_made();
                                uint64_t pf1 = g_pf_count;
                                kprintf("[t] %ds syscalls +%lu faults +%lu\n",
                                        q + 1, ns - ps, (unsigned long)(pf1 - pf0));
                                if (ns - ps > 50000) lx_ring_top();
                                else if (ns - ps < 400) {
                                    int bp = app_biggest_pid();
                                    app_wait_summary(bp > 0 ? bp : fpid);
                                    if (ns == ps) {
                                        static int dumped;
                                        if (dumped++ < 2) {
                                            kprintf("[t] ZERO syscalls in a second -- every thread is "
                                                    "blocked. The futex ledger:\n");
                                            app_futex_dump();
                                        }
                                    }
                                    lx_trace_dump_pid("this quiet second", 10, bp > 0 ? bp : fpid);
                                }
                                ps = ns; pf0 = pf1;
                                {   uint32_t pw = 0, ph = 0; wl_largest_window(&pw, &ph);
                                    if (pw >= 640 && ph >= 480) {
                                        kprintf("[t] PAINTED at t=%ds\n", q + 1);
                                        for (int k = 0; k < 40; k++) {
                                            task_sleep_ms(15000);
                                            {   static unsigned long psc, ppf;
                                                unsigned long sc = lx_syscalls_made(), pfn = g_pf_count;
                                                kprintf("[page] --- sample %d, %ds after the first paint "
                                                        "(+%lu syscalls, +%lu faults since the last) ---\n",
                                                        k + 1, (k + 1) * 15,
                                                        sc > psc ? sc - psc : 0,
                                                        pfn > ppf ? pfn - ppf : 0);
                                                psc = sc; ppf = pfn; }
                                            {   extern void lx_syscall_top(int);
                                                extern void lx_syscall_time_top(int);
                                                lx_syscall_top(6);
                                                lx_syscall_time_top(6); }
                                            {   static uint64_t pc, ps, ph;
                                                uint64_t c = 0, se = 0, h = 0, cx = 0, chh = 0;
                                                ata_io_stats(&c, &se, &h, &cx, &chh);
                                                kprintf("[diskrate] +%lu command(s), +%lu sector(s), "
                                                        "+%lu cache hit(s) since the last sample\n",
                                                        (unsigned long)(c > pc ? c - pc : 0),
                                                        (unsigned long)(se > ps ? se - ps : 0),
                                                        (unsigned long)(h > ph ? h - ph : 0));
                                                pc = c; ps = se; ph = h; }
                                            if (wl_page_probe(0x101820)) {
                                                static int said_page;
                                                if (!said_page) {
                                                    said_page = 1;
                                                    kprintf("[page] the page is on screen at sample %d "
                                                            "-- sampling on to the end of the window so "
                                                            "this run is comparable with one that never "
                                                            "renders (use ffshow to watch instead)\n",
                                                            k + 1);
                                                }
                                            }
                                            if (k == 19 || k == 39) wl_page_dump();
                                            if (k == 6 || k == 14 || k == 24) {
                                                uint32_t pw2 = 0, ph2 = 0;
                                                wl_largest_window(&pw2, &ph2);
                                                int mx = (int)pw2 / 2, my = (int)ph2 / 2;
                                                kprintf("[page] poking the browser: motion to %d,%d, a click and a key\n",
                                                        mx, my);
                                                wl_post_motion(mx, my);
                                                wl_post_motion(mx + 3, my + 2);
                                                wl_post_button(mx + 3, my + 2, 0x110 , 1);
                                                wl_post_button(mx + 3, my + 2, 0x110, 0);
                                                wl_post_key(31 , 1);
                                                wl_post_key(31, 0);
                                            }
                                            if (k == 4 || k == 20 || k == 38) {
                                                int pids[16];
                                                int np = app_live_pids(pids, 16);
                                                kprintf("[page] %d live Linux process(es):", np);
                                                for (int j = 0; j < np; j++)
                                                    kprintf(" pid %d (%d thr)", pids[j],
                                                            app_thread_count(pids[j]));
                                                kprintf("\n");
                                                for (int j = 0; j < np; j++)
                                                    if (app_thread_count(pids[j]) > 2) {
                                                        app_wait_summary(pids[j]);
                                                        app_unix_fds_report(pids[j]);
                                                        lx_trace_dump_pid("this process", 8, pids[j]);
                                                    }
                                            }
                                            {   int cp2 = 0, cs2 = lx_fatal_signal(&cp2);
                                                if (cs2) { kprintf("[page] pid %d CRASHED with signal %d "
                                                                   "during the page wait\n", cp2, cs2); break; } }
                                        }
                                        break;
                                    }
                                }
                                {   int cpid = 0, csig = lx_fatal_signal(&cpid);
                                    if (csig) {
                                        kprintf("[t] *** pid %d CRASHED with signal %d at t=%ds -- "
                                                "everything after this is the corpse, not a hang ***\n",
                                                cpid, csig, q + 1);
                                        break;
                                    }
                                }
                                if (app_state_of(fpid) < 0 && wl_clients_connected() < 2) {
                                    kprintf("[t] no Wayland client left at t=%ds "
                                            "(launcher pid %d also gone)\n", q + 1, fpid);
                                    break;
                                }
                            }
                        }
                        for (int t = 0; t < 24; t++) {
                            task_sleep_ms(15000);
                            unsigned long now = lx_syscalls_made();
                            int st = app_state_of(fpid);
                            int bp2 = app_biggest_pid();
                            kprintf("[ff] t=%ds launcher pid %d state=%d, browser pid %d, "
                                    "%u Wayland client(s), syscalls +%lu, %lu unaligned madvise, "
                                    "%lu unaligned mprotect, %lu truncated path(s)\n",
                                    (t + 1) * 15, fpid, st, bp2, wl_clients_connected(), now - prev,
                                    app_madv_unaligned() - madv0, app_mprot_unaligned() - mprot0,
                                    lx_path_truncations() - trunc0);
                            prev = now;
                            {   int cpid = 0, csig = lx_fatal_signal(&cpid);
                                if (csig) { kprintf("[ff] *** pid %d CRASHED with signal %d ***\n",
                                                    cpid, csig); break; } }
                            if (st < 0 && wl_clients_connected() < 2) {
                                kprintf("[ff] no Wayland client left (launcher pid %d also gone)\n", fpid);
                                break;
                            }
                            {   uint32_t pw = 0, ph = 0; wl_largest_window(&pw, &ph);
                                if (pw >= 640 && ph >= 480) {
                                    kprintf("[time] FIRST PAINT at %lu ms since boot\n",
                                            (unsigned long)timer_ms());
                                    kprintf("[ff] it has PAINTED: a %ux%u window is ready -- "
                                            "handing over to the desktop now rather than at t=360s\n", pw, ph);
                                    wl_page_probe(0x101820);
                                    kmain_budget("Firefox has painted its first frame");
                                    break;
                                }
                            }
                            app_dump_threads(fpid);
                            if (t == 7 || t == 15 || t == 23) {
                                lx_trace_dump_last("the Firefox heartbeat", 24);
                                app_futex_dump();
                            }
                        }
                    }
                }
                if (g_fftest) {
                    static const char *av_ff[] = { "--version" };
                    kprintf("[ff] running FIREFOX --version...\n");
                    int frc = app_run_linux_sync("/disk2/usr/lib64/firefox/firefox", av_ff, 1, 1200000);
                    kprintf("[ff] firefox --version -> %d\n", frc);
                }
                {   uint32_t ew = 0, eh = 0; wl_largest_window(&ew, &eh);
                    kprintf("[wl] window ready: root surface %ux%u, biggest client tree %ux%u -- "
                            "handing over to the desktop\n",
                            wl_last_width(), wl_last_height(), ew, eh); }
                if (wl_messages_handled() < 4) lx_trace_dump("a stalled Wayland client");
                kprintf("[wl] summary: %u client(s), %u message(s), %u global(s) sent\n",
                        wl_clients_connected(), wl_messages_handled(), wl_globals_sent());
            }
        }
        if (g_ffshot) {
            vfs_mkdir("/disk2/tmp");
            static const char *av_fs[] = { "--headless", "--no-remote", "--new-instance",
                                           "--screenshot", "/tmp/ffshot.png",
                                           "--window-size", "400,300",
                                           "file:///ffpage.html" };
            kprintf("[ff] FIREFOX HEADLESS: rendering a page to /tmp/ffshot.png...\n");
            int src = app_run_linux_sync("/disk2/usr/lib64/firefox/firefox", av_fs, 8, 1500000);
            kprintf("[ff] firefox --screenshot -> %d\n", src);
            struct statx sx;
            if (vfs_stat("/disk2/tmp/ffshot.png", &sx) == 0 && sx.stx_size > 0) {
                uint8_t hdr[8]; long got = vfs_pread("/disk2/tmp/ffshot.png", hdr, 8, 0);
                kprintf("[ff] FFSHOT: %lu bytes, first 8 = %02x %02x %02x %02x %02x %02x %02x %02x (want 89 50 4e 47)\n",
                        (unsigned long)sx.stx_size, hdr[0], hdr[1], hdr[2], hdr[3],
                        hdr[4], hdr[5], hdr[6], hdr[7]);
                (void)got;
                {
                    static uint8_t pb[2048];
                    long off = 0, total = (long)sx.stx_size;
                    kprintf("[ff] FFSHOT-PNGBEGIN %ld\n", total);
                    while (off < total) {
                        long want = total - off; if (want > (long)sizeof pb) want = (long)sizeof pb;
                        long n = vfs_pread("/disk2/tmp/ffshot.png", pb, (unsigned long)want, (uint64_t)off);
                        if (n <= 0) { kprintf("\n[ff] FFSHOT-PNGCUT at %ld (pread -> %ld)\n", off, n); break; }
                        for (long i = 0; i < n; i++) {
                            kprintf("%02x", pb[i]);
                            if (((off + i + 1) % 48) == 0) kprintf("\n");
                        }
                        off += n;
                    }
                    kprintf("\n[ff] FFSHOT-PNGEND %ld\n", off);
                }
            } else {
                kprintf("[ff] FFSHOT: no PNG was written\n");
            }
        }
        if (g_lxclaude_test) {
            {
                static const struct { uint64_t off; const char *want; } deep[] = {
                    { 0u,         "7f454c46" },
                    { 67108864u,  "3741b801" },
                    { 134217728u, "9f404025" },
                    { 201326592u, "4f662874" },
                };
                for (int d = 0; d < 4; d++) {
                    uint8_t rb[4] = {0,0,0,0};
                    long got = vfs_pread("/disk2/usr/bin/claude", rb, 4, deep[d].off);
                    kprintf("[lxclaude] read@%lu -> %ld bytes %02x%02x%02x%02x (want %s)\n",
                            (unsigned long)deep[d].off, got, rb[0], rb[1], rb[2], rb[3], deep[d].want);
                }
            }
            static const char *av_cv1[] = { "--version" };
            kprintf("[lxclaude] running CLAUDE CODE (214 MB non-PIE ET_EXEC at 0x200000)...\n");
            if (g_lxtrace_make) g_lx_systrace = 1;
            int crc1 = app_run_linux_sync("/disk2/usr/bin/claude", av_cv1, 1, 900000);
            g_lx_systrace = 0;
            kprintf("[lxclaude] claude --version -> %d\n", crc1);

            static const char *av_ch[] = { "--help" };
            kprintf("[lxclaude] running CLAUDE CODE --help (the full CLI, not a constant)...\n");
            int crc2 = app_run_linux_sync("/disk2/usr/bin/claude", av_ch, 1, 900000);
            kprintf("[lxclaude] claude --help -> %d\n", crc2);
            static const char *av_cp[] = { "-p", "say hi" };
            kprintf("[lxclaude] running CLAUDE CODE -p (config + DNS + TLS + HTTP)...\n");
            int crc3 = app_run_linux_sync("/disk2/usr/bin/claude", av_cp, 2, 300000);
            kprintf("[lxclaude] claude -p -> %d\n", crc3);
            app_set_next_env("ANTHROPIC_API_KEY=sk-ant-api03-osdev-placeholder-this-is-not-a-real-key");
            kprintf("[lxclaude] running CLAUDE CODE -p WITH a (fake) key: DNS + TLS + HTTP for real...\n");
            int crc4 = app_run_linux_sync("/disk2/usr/bin/claude", av_cp, 2, 300000);
            kprintf("[lxclaude] claude -p (fake key) -> %d\n", crc4);
        }
        if (g_lxask) {
            static const char *av_ask[] = { "--dangerously-skip-permissions", "--debug", "-p",
                                            "Reply with exactly: OS-DEV" };
            static const char *av_bash[] = { "--dangerously-skip-permissions", "--debug", "-p",
                                             "Use the Bash tool to run exactly: echo OSDEV-BASH-OK" };
            static const char *av_edit[] = { "--dangerously-skip-permissions", "--debug", "-p",
                                             "Create the file /src/OSDEV-EDIT.txt containing "
                                             "exactly the line OSDEV-EDIT-OK, then read it back with "
                                             "the Read tool and reply with its contents." };
            const char **av_use2 = g_lxedit ? av_edit : (g_lxbash ? av_bash : av_ask);
            app_set_next_env("IS_SANDBOX=1");
            app_set_next_cwd("/disk2/src");
            kprintf("[lxask] PHASE 7 DEMO: claude -p, in /src, on this kernel...\n");
            int arc = app_run_linux_sync("/disk2/usr/bin/claude", av_use2, 4, 900000);
            kprintf("[lxask] claude -p -> %d\n", arc);
        }
        if (g_lxinet_test) {
            kprintf("[lxabi] launching the AF_INET socket test (DNS + HTTP over poll)...\n");
            int inetrc = app_run_linux_sync("/disk2/lxinet", 0, 0, 60000);
            kprintf("[lxabi] lxinet exit -> %d\n", inetrc);
            kprintf("[lxabi] launching the glibc getaddrinfo probe...\n");
            int gairc = app_run_linux_sync("/disk2/lxgai", 0, 0, 60000);
            kprintf("[lxabi] lxgai exit -> %d\n", gairc);
        }
        if (g_lxsigctx) {
            kprintf("[lxabi] the signal context a JVM depends on, asked directly...\n");
            int scrc = app_run_linux_sync("/disk2/lxsigctx", 0, 0, 120000);
            kprintf("[lxabi] lxsigctx exit -> %d\n", scrc);
        }
        if (g_lxjava) {
            static const char *jv_ver[] = { "-XX:-UsePerfData", "-version" };
            static const char *jv_ser[] = { "-XX:-UsePerfData", "--enable-native-access=ALL-UNNAMED", "-XX:+UseSerialGC",
                                            "-Xmx512m", "-cp", "/opt/lxjava", "LxJava" };
            static const char *jv_def[] = { "-XX:-UsePerfData", "--enable-native-access=ALL-UNNAMED",
                                            "-Xmx512m", "-cp", "/opt/lxjava", "LxJava" };
            const char *java = "/disk2/opt/jdk/bin/java";
            kprintf("[lxjava] java -version...\n");
            int j1 = app_run_linux_sync(java, jv_ver, 2, 300000);
            kprintf("[lxjava] java -version exit -> %d\n", j1);
            kprintf("[lxjava] LxJava under the Serial collector...\n");
            int j2 = app_run_linux_sync(java, jv_ser, 7, 600000);
            kprintf("[lxjava] LxJava (SerialGC) exit -> %d\n", j2);
            kprintf("[lxjava] LxJava under the default collector...\n");
            int j3 = app_run_linux_sync(java, jv_def, 6, 600000);
            kprintf("[lxjava] LxJava (default GC) exit -> %d\n", j3);
            kprintf("[lxjava] DONE: version %d, serial %d, default %d\n", j1, j2, j3);
        }
        if (g_lxport) {
            kprintf("[lxabi] 480 datagram sockets at once: does any local port repeat?...\n");
            int prc = app_run_linux_sync("/disk2/lxport", 0, 0, 120000);
            kprintf("[lxabi] lxport exit -> %d\n", prc);
        }
        if (g_lxdns && !g_lxdns_spawned) {
            static const char *av_serial[] = { "1", "200", "50" };
            static const char *av_conc[]   = { "12", "80", "30" };
            kprintf("[lxabi] getaddrinfo, ARM 1 of 2: 1 thread x 200 lookups (the control)...\n");
            int dnsrc = app_run_linux_sync("/disk2/lxdns", av_serial, 3, 300000);
            kprintf("[lxabi] lxdns serial exit -> %d\n", dnsrc);
            kprintf("[lxabi] getaddrinfo, ARM 2 of 2: 12 threads x 80 lookups (the treatment)...\n");
            int dnsrc2 = app_run_linux_sync("/disk2/lxdns", av_conc, 3, 300000);
            kprintf("[lxabi] lxdns concurrent exit -> %d\n", dnsrc2);
        }
        if (g_lxtool_test) {
            static const char *av_asver[] = { "--version" };
            static const char *av_as[]    = { "-o", "/t.o", "/hello.s" };
            static const char *av_ld[]    = { "--no-dynamic-linker", "-pie", "-e", "_start",
                                              "-o", "/t.elf", "/t.o" };
            vfs_remove("/disk2/t.o");
            vfs_remove("/disk2/t.elf");
            kprintf("[lxtool] running the borrowed GNU assembler...\n");
            int rc = app_run_linux_sync("/disk2/usr/bin/as", av_asver, 1, 120000);
            kprintf("[lxtool] as --version -> %d\n", rc);
            kprintf("[lxtool] assembling /hello.s -> /t.o ...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/as", av_as, 3, 120000);
            kprintf("[lxtool] as -> %d\n", rc);
            kprintf("[lxtool] linking /t.o -> /t.elf ...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/ld", av_ld, 7, 120000);
            kprintf("[lxtool] ld -> %d\n", rc);
            kprintf("[lxtool] running the program OS-DEV just built...\n");
            rc = app_run_linux_sync("/disk2/t.elf", 0, 0, 60000);
            kprintf("[lxtool] SELFBUILT exit -> %d\n", rc);

            vfs_remove("/disk2/t.s");
            vfs_remove("/disk2/tc.o");
            vfs_remove("/disk2/tc.elf");
            static const char *av_cc1[] = { "-quiet", "-nostdinc", "/hello.c", "-o", "/t.s" };
            static const char *av_as2[] = { "-o", "/tc.o", "/t.s" };
            static const char *av_ld2[] = { "--no-dynamic-linker", "-pie", "-e", "_start",
                                            "-o", "/tc.elf", "/tc.o" };
            kprintf("[lxtool] COMPILING /hello.c with real GCC (cc1)...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/cc1", av_cc1, 5, 180000);
            kprintf("[lxtool] cc1 -> %d\n", rc);
            kprintf("[lxtool] assembling the compiler's output...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/as", av_as2, 3, 120000);
            kprintf("[lxtool] as(cc1 output) -> %d\n", rc);
            rc = app_run_linux_sync("/disk2/usr/bin/ld", av_ld2, 7, 120000);
            kprintf("[lxtool] ld(cc1 output) -> %d\n", rc);
            kprintf("[lxtool] running the C program OS-DEV just compiled...\n");
            rc = app_run_linux_sync("/disk2/tc.elf", 0, 0, 60000);
            kprintf("[lxtool] CCSELF exit -> %d\n", rc);

            vfs_remove("/disk2/mk.s");
            vfs_remove("/disk2/mk.o");
            vfs_remove("/disk2/mk.elf");
            static const char *av_make[] = { "-f", "/Makefile.guest" };
            kprintf("[lxtool] running GNU make inside OS-DEV...\n");
            if (g_lxtrace_make) g_lx_systrace = 1;
            rc = app_run_linux_sync("/disk2/usr/bin/make", av_make, 2, 240000);
            g_lx_systrace = 0;
            kprintf("[lxtool] make -> %d\n", rc);
            kprintf("[lxtool] running what make built...\n");
            rc = app_run_linux_sync("/disk2/mk.elf", 0, 0, 60000);
            kprintf("[lxtool] MAKEBUILT exit -> %d\n", rc);

        }
        if (g_lxnode_test) {
            int rc;
            static const char *av_nv[] = { "--version" };
            kprintf("[lxnode] running real Node.js...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/node", av_nv, 1, 600000);
            kprintf("[lxnode] node --version -> %d\n", rc);

            static const char *av_ne[] = { "-e", "console.log('LXNODE:', 1+1, process.platform, process.arch)" };
            kprintf("[lxnode] running JavaScript...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/node", av_ne, 2, 600000);
            kprintf("[lxnode] node -e -> %d\n", rc);

            static const char *av_nf[] = { "-e",
                "const fs=require('fs');fs.writeFileSync('/nodetest.txt','hello from node in OS-DEV\\n');"
                "const s=fs.readFileSync('/nodetest.txt','utf8');"
                "console.log('LXNODEFS:', s.trim().length, fs.statSync('/nodetest.txt').size, fs.readdirSync('/').length>0);" };
            kprintf("[lxnode] running JavaScript that does FILE I/O...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/node", av_nf, 2, 600000);
            kprintf("[lxnode] node fs -> %d\n", rc);

            vfs_remove("/disk2/nodesock");
            static const char *av_ns[] = { "-e",
                "const net=require('net');"
                "const s=net.createServer(c=>c.on('data',d=>c.write('echo:'+d)));"
                "s.listen('/nodesock',()=>{const k=net.connect('/nodesock',()=>k.write('ping'));"
                "k.on('data',d=>{console.log('LXNODESOCK:',d.toString());k.end();s.close();});});" };
            kprintf("[lxnode] running JavaScript that uses SOCKETS...\n");
            if (g_lxtrace_make) g_lx_systrace = 1;
            rc = app_run_linux_sync("/disk2/usr/bin/node", av_ns, 2, 600000);
            g_lx_systrace = 0;
            kprintf("[lxnode] node net -> %d\n", rc);

            static const char *av_nn[] = { "-e",
                "const http=require('http');"
                "http.get('http://example.com/',r=>{let n=0;"
                "r.on('data',d=>{n+=d.length;});"
                "r.on('end',()=>console.log('LXNODEHTTP:',r.statusCode,n));})"
                ".on('error',e=>console.log('LXNODEHTTP-ERR:',e.message));" };
            kprintf("[lxnode] running JavaScript that uses the NETWORK (DNS + HTTP)...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/node", av_nn, 2, 900000);
            kprintf("[lxnode] node http -> %d\n", rc);

            static const char *av_nt[] = { "-e",
                "const https=require('https');"
                "https.get('https://example.com/',r=>{let n=0;"
                "r.on('data',d=>{n+=d.length;});"
                "r.on('end',()=>console.log('LXNODETLS:',r.statusCode,n));})"
                ".on('error',e=>console.log('LXNODETLS-ERR:',e.message));" };
            kprintf("[lxnode] running JavaScript that uses HTTPS (TLS via Node's OpenSSL)...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/node", av_nt, 2, 900000);
            kprintf("[lxnode] node https -> %d\n", rc);

            static const char *av_hs[] = { "-e",
                "let keep=[];let total=0;"
                "for(let r=0;r<12;r++){let a=[];"
                "for(let i=0;i<24;i++){a.push(Buffer.alloc(1<<20,r+i));total+=1<<20;}"
                "keep.push(a[0]);if(global.gc)global.gc();}"
                "let sum=0;for(const b of keep)sum+=b[0];"
                "console.log('LXNODEHEAP:',(total>>20),'MiB churned, keep',keep.length,'sum',sum);" };
            kprintf("[lxnode] running a JavaScript HEAP STRESS (hundreds of MB)...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/node", av_hs, 2, 900000);
            kprintf("[lxnode] node heap -> %d\n", rc);

            static const char *av_cv[] = { "--version" };
            kprintf("[lxnode] running CLAUDE CODE (214 MB single-file Node app)...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/claude", av_cv, 1, 900000);
            kprintf("[lxnode] claude --version -> %d\n", rc);
        }
        if (g_lxgcc_test) {
            int rc;
            vfs_remove("/disk2/elf.o");
            static const char *av_gcc[] = {
                "-std=gnu11", "-ffreestanding", "-nostdlib", "-fno-stack-protector",
                "-fno-pic", "-fno-pie", "-mno-red-zone", "-mgeneral-regs-only",
                "-fwrapv", "-fno-omit-frame-pointer", "-Wall", "-Wextra",
                "-I/src/kernel/include", "-O2", "-c", "/src/kernel/elf.c", "-o", "/elf.o"
            };
            vfs_remove("/disk2/big.o");
            static const char *av_bigas[] = { "-o", "/big.o", "/big.s" };
            kprintf("[lxtool] assembling a large .s (496 KB)...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/as", av_bigas, 3, 240000);
            kprintf("[lxtool] as(big.s) -> %d\n", rc);
            if (g_lxtrace_make) g_lx_systrace = 1;
            kprintf("[lxtool] COMPILING OS-DEV's OWN kernel/elf.c with the real gcc driver...\n");
            rc = app_run_linux_sync("/disk2/usr/bin/gcc", av_gcc, 18, 1200000);
            g_lx_systrace = 0;
            kprintf("[lxtool] gcc(kernel/elf.c) -> %d\n", rc);
            static const char *av_nm[] = { "/elf.o" };
            rc = app_run_linux_sync("/disk2/usr/bin/nm", av_nm, 1, 60000);
            kprintf("[lxtool] nm(elf.o) -> %d\n", rc);
        }
        if (g_lxbuild_test) {
            int rc;
            kprintf("[lxbuild] building OS-DEV's OWN KERNEL inside OS-DEV...\n");
            static const char *av_kb[] = { "-C", "/src", "-j4", "--jobserver-style=pipe" };
            rc = -1;
            for (int pass = 1; pass <= 4 && rc != 0; pass++) {
                rc = app_run_linux_sync("/disk2/usr/bin/make", av_kb, 4, 2400000);
                kprintf("[lxbuild] make pass %d -> %d\n", pass, rc);
            }
            kprintf("[lxbuild] make -> %d\n", rc);
            vfs_dirent *kents = kmalloc(64 * sizeof *kents);
            int kn = kents ? vfs_list_path("/disk2/src", kents, 64) : 0, ksz = -1;
            for (int i = 0; i < kn; i++) {
                const char *nm = kents[i].name;
                if (nm[0]=='k'&&nm[1]=='e'&&nm[2]=='r'&&nm[3]=='n'&&nm[4]=='e'&&nm[5]=='l'&&
                    nm[6]=='3'&&nm[7]=='2'&&nm[8]=='.'&&nm[9]=='e'&&nm[10]=='l'&&nm[11]=='f'&&!nm[12])
                    ksz = (int)kents[i].size;
            }
            if (kents) kfree(kents);
            if (ksz > 0) kprintf("[lxbuild] kernel32.elf built in-guest: %d bytes\n", ksz);
            else         kprintf("[lxbuild] kernel32.elf MISSING -- the build produced no kernel\n");
        }
        lx_env_ready: ;
    }

    if (!g_nodisk && fat32_mount() == 0) {
        kprintf("[ ok ] mounted FAT32 volume (ATA primary master).\n\n");
        if (g_fatjournal_test)
            fat32_journal_selftest();
        vfs_dirent *ents = kmalloc(32 * sizeof *ents);
        int n = ents ? vfs_list(ents, 32) : 0;
        kprintf("  / contains %d file(s):\n", n);
        for (int i = 0; i < n; i++)
            kprintf("    %s  (%u bytes)\n", ents[i].name, ents[i].size);
        if (ents) kfree(ents);
        char fbuf[256];
        long r = vfs_read("README.TXT", fbuf, sizeof(fbuf) - 1);
        if (r > 0) {
            fbuf[r] = '\0';
            kprintf("  --- README.TXT ---\n%s  -------------------\n\n", fbuf);
        }
    } else {
        kprintf("[warn] no FAT32 disk found (run with a disk image).\n\n");
    }

    partition_enumerate();
    kprintf("\n");

    if (g_nodisk) {
        kprintf("[boot] nodisk: skipping ALL disk-write self-tests (ata/ahci/nvme/virtio-blk/blockdev/raid) — real disks left untouched\n");
    } else {
    ata_dma_selftest();
    ata_lba48_selftest();
    ata_cache_selftest();
    if (g_diskbench) { extern void bcache_selftest(void); bcache_selftest(); ata_diskbench(); }
    }

    ahci_init();
    ahci_selftest();

    atapi_selftest();

    virtio_blk_init();
    if (!g_nodisk) virtio_blk_selftest();

    virtio_rng_init();
    virtio_rng_selftest();

    virtio_console_init();
    virtio_console_selftest();

    nvme_init();
    if (!g_nodisk) nvme_selftest();

    floppy_init();
    if (!g_nodisk) floppy_selftest();

    virtio_gpu_init();
    virtio_gpu_selftest();

    if (g_lxgl) {
        { extern int g_wl_drm_enable;
          if (g_wl_drm_enable) app_set_next_env("LXGL_WAYLAND=1"); }
        kprintf("[lxabi] the GL chain: EGL -> Mesa virgl -> our render node -> the host GPU (%s)...\n",
                ({ extern int g_wl_drm_enable; g_wl_drm_enable; })
                    ? "WAYLAND platform, as Firefox does it" : "surfaceless");
        int grc = app_run_linux_sync("/disk2/lxgl", 0, 0, 60000);
        kprintf("[lxabi] lxgl exit -> %d\n", grc);
    }
    if (g_lxnvdrm) {
        kprintf("[lxabi] the nouveau render node: VERSION, NVIF, GETPARAM, drmGetDevice2, then Mesa's nvc0 via gbm...\n");
        int nrc = app_run_linux_sync("/disk2/lxnvdrm", 0, 0, 60000);
        kprintf("[lxabi] lxnvdrm exit -> %d\n", nrc);
    }
    if (g_lxdrm) {
        kprintf("[lxabi] the DRM render node: VERSION, GETPARAM, GET_CAPS...\n");
        int drc = app_run_linux_sync("/disk2/lxdrm", 0, 0, 30000);
        kprintf("[lxabi] lxdrm exit -> %d\n", drc);
    }

    svga_init();
    svga_selftest();

    if (usb_tablet_init() == 0) {
        kprintf("[ ok ] USB tablet active (absolute pointer).\n");
    } else {
        mouse_init();
        kprintf("[ ok ] PS/2 mouse on IRQ12 (relative fallback).\n");
    }

    usb_storage_init();
    usb_storage_selftest();

    ext2_set_clock(rtc_unix);
    ext2_set_cache_drop(ext2_cache_drop_hook);
    ext2_set_raw_read(ext2_raw_read_hook);

    usb_kbd_init();
    usb_kbd_selftest();

    ehci_init();
    ehci_selftest();

    xhci_init();
    xhci_selftest();

    blockdev_enumerate();
    if (!g_nodisk) {
        blockdev_selftest();
        dm_selftest();
    }
    kprintf("\n");

    if (g_selftest) {
        sched_selftest();
        rtc_selftest();
        pci_selftest();
        console_selftest();
        vmm_tlb_selftest();
        app_reap_selftest();
        app_pendq_selftest();
        console_panic_selftest();
    }
    app_memfd_selftest();
    { extern void app_memfd_start_reclaimer(void); app_memfd_start_reclaimer(); }
    { extern void vmm_hhdm_selftest(void); vmm_hhdm_selftest(); }
    { extern void app_fault_vaddr_selftest(void); app_fault_vaddr_selftest(); }
    if (g_e2pcrace_test) { extern void ext2_path_cache_race_test(void); ext2_path_cache_race_test(); }
    if (g_e2big_test) { extern void ext2_bigfile_race_test(void); ext2_bigfile_race_test(); }
    ipc_selftest();
    module_selftest();
    if (g_termtest) app_term_selftest();

    kmain_budget("the desktop is taking over");

    kprintf("[main] launching the desktop environment...\n");
    speaker_chime();
    desktop_run();
}
