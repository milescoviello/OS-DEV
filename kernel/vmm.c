#include "smp.h"
#include "vmm.h"
#include "pmm.h"
#include "string.h"
#include "console.h"

extern int app_fault_handle(uint64_t cr2, uint64_t err);

#define PML4_IDX(v) (((v) >> 39) & 0x1FF)
#define PDPT_IDX(v) (((v) >> 30) & 0x1FF)
#define PD_IDX(v)   (((v) >> 21) & 0x1FF)
#define PT_IDX(v)   (((v) >> 12) & 0x1FF)

#define ADDR_MASK   0x000FFFFFFFFFF000ull

static uint64_t kernel_pml4;

static volatile int vmm_lock;
static inline uint64_t vmm_lock_take(void) {
    uint64_t fl;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(fl) :: "memory");
    while (__atomic_exchange_n(&vmm_lock, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    return fl;
}
static inline void vmm_lock_give(uint64_t fl) {
    __atomic_store_n(&vmm_lock, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(fl) : "memory", "cc");
}

static int g_hhdm_ready;
static uint64_t *phys_to_table(uint64_t phys) {
    return (uint64_t *)(uintptr_t)(g_hhdm_ready ? HHDM_BASE + phys : phys);
}

static uint64_t read_cr3(void) {
    uint64_t v;
    __asm__ volatile("mov %%cr3, %0" : "=r"(v));
    return v;
}

void vmm_invlpg_one(uint64_t virt) {
    __asm__ volatile("invlpg (%0)" : : "r"(virt) : "memory");
}
static void invlpg(uint64_t virt) {
    __asm__ volatile("invlpg (%0)" : : "r"(virt) : "memory");
}

static uint64_t *next_table(uint64_t *table, uint64_t idx, uint64_t flags) {
    if (!(table[idx] & PTE_PRESENT)) {
        uint64_t frame = pmm_alloc_frame();
        if (!frame) return 0;
        memset(phys_to_table(frame), 0, PAGE_SIZE);
        table[idx] = frame | PTE_PRESENT | PTE_WRITABLE | (flags & PTE_USER);
    } else if (flags & PTE_USER) {
        table[idx] |= PTE_USER;
    }
    return phys_to_table(table[idx] & ADDR_MASK);
}

static int do_map(uint64_t pml4_phys, uint64_t virt, uint64_t phys, uint64_t flags) {
    uint64_t f = vmm_lock_take();
    uint64_t *pml4 = phys_to_table(pml4_phys);
    uint64_t *pdpt = next_table(pml4, PML4_IDX(virt), flags);
    uint64_t *pd   = pdpt ? next_table(pdpt, PDPT_IDX(virt), flags) : 0;
    if (pd && (pd[PD_IDX(virt)] & (PTE_PRESENT | PTE_HUGE)) == (PTE_PRESENT | PTE_HUGE)) {
        uint64_t e    = pd[PD_IDX(virt)];
        uint64_t base = e & ~0x1FFFFFull;
        uint64_t lf   = e & (PTE_WRITABLE | PTE_USER | PTE_NX | PTE_PCD | PTE_PWT);
        uint64_t ptphys = pmm_alloc_frame();
        if (!ptphys) { vmm_lock_give(f); return -1; }
        uint64_t *npt = phys_to_table(ptphys);
        for (int i = 0; i < 512; i++)
            npt[i] = (base + (uint64_t)i * PAGE_SIZE) | PTE_PRESENT | lf;
        pd[PD_IDX(virt)] = ptphys | PTE_PRESENT | PTE_WRITABLE | (e & PTE_USER);
        uint64_t hbase = virt & ~0x1FFFFFull;
        for (uint64_t off = 0; off < 0x200000; off += PAGE_SIZE) invlpg(hbase + off);
    }
    uint64_t *pt   = pd   ? next_table(pd,   PD_IDX(virt),   flags) : 0;
    if (!pt) { vmm_lock_give(f); return -1; }

    int was_present = (pt[PT_IDX(virt)] & PTE_PRESENT) != 0;
    pt[PT_IDX(virt)] = (phys & ADDR_MASK) | PTE_PRESENT | flags;
    if (was_present) invlpg(virt);
    vmm_lock_give(f);
    return 0;
}

int vmm_map(uint64_t virt, uint64_t phys, uint64_t flags) {
    return do_map(read_cr3() & ADDR_MASK, virt, phys, flags);
}

int vmm_map_to(uint64_t pml4_phys, uint64_t virt, uint64_t phys, uint64_t flags) {
    return do_map(pml4_phys & ADDR_MASK, virt, phys, flags);
}

uint64_t vmm_create_address_space(void) {
    uint64_t *bpml4 = phys_to_table(kernel_pml4);

    uint64_t newp = pmm_alloc_frame();
    if (!newp) return 0;
    uint64_t *npml4 = phys_to_table(newp);
    memset(npml4, 0, PAGE_SIZE);

    for (int i = 256; i < 512; i++)
        npml4[i] = bpml4[i];

    uint64_t *bpdpt = phys_to_table(bpml4[0] & ADDR_MASK);
    uint64_t newpdpt = pmm_alloc_frame();
    if (!newpdpt) { pmm_free_frame(newp); return 0; }
    uint64_t *npdpt = phys_to_table(newpdpt);
    for (int i = 0; i < 512; i++)
        npdpt[i] = bpdpt[i];
    npdpt[0] = 0;

    npml4[0] = newpdpt | PTE_PRESENT | PTE_WRITABLE | PTE_USER;
    return newp;
}

void vmm_destroy_address_space(uint64_t cr3) {
    cr3 &= ADDR_MASK;
    if (!cr3 || cr3 == kernel_pml4) return;
    if (cr3 == (read_cr3() & ADDR_MASK)) return;

    uint64_t *pml4  = phys_to_table(cr3);
    uint64_t *bpml4 = phys_to_table(kernel_pml4);

    for (int top = 0; top < 256; top++) {
        uint64_t pml4e = pml4[top];
        if (!(pml4e & PTE_PRESENT)) continue;
        if ((bpml4[top] & PTE_PRESENT) && (pml4e & ADDR_MASK) == (bpml4[top] & ADDR_MASK)) continue;
        uint64_t pdpt_phys = pml4e & ADDR_MASK;
        uint64_t *pdpt  = phys_to_table(pdpt_phys);
        uint64_t *bpdpt = (bpml4[top] & PTE_PRESENT) ? phys_to_table(bpml4[top] & ADDR_MASK) : 0;
        for (int i = 0; i < 512; i++) {
            if (!(pdpt[i] & PTE_PRESENT)) continue;
            if (bpdpt && (bpdpt[i] & PTE_PRESENT) &&
                (pdpt[i] & ADDR_MASK) == (bpdpt[i] & ADDR_MASK)) continue;
            if (pdpt[i] & PTE_HUGE) continue;
            uint64_t *pd = phys_to_table(pdpt[i] & ADDR_MASK);
            for (int j = 0; j < 512; j++) {
                if (!(pd[j] & PTE_PRESENT)) continue;
                if (pd[j] & PTE_HUGE) { pmm_free_contiguous(pd[j] & ~0x1FFFFFull, 512); continue; }
                uint64_t *pt = phys_to_table(pd[j] & ADDR_MASK);
                for (int k = 0; k < 512; k++)
                    if (pt[k] & PTE_PRESENT) pmm_free_frame(pt[k] & ADDR_MASK);
                pmm_free_frame(pd[j] & ADDR_MASK);
            }
            pmm_free_frame(pdpt[i] & ADDR_MASK);
        }
        pmm_free_frame(pdpt_phys);
    }
    pmm_free_frame(cr3);
}

int vmm_fork_cow(uint64_t child_cr3) {
    uint64_t cr3 = read_cr3() & ADDR_MASK;
    uint64_t *pml4  = phys_to_table(cr3);
    uint64_t *bpml4 = phys_to_table(kernel_pml4);
    int rc = 0;
    int cas_retries = 0;
    for (int top = 0; top < 256 && rc == 0; top++) {
    uint64_t pml4e = pml4[top];
    if (!(pml4e & PTE_PRESENT)) continue;
    if ((bpml4[top] & PTE_PRESENT) && (pml4e & ADDR_MASK) == (bpml4[top] & ADDR_MASK)) continue;
    uint64_t *pdpt  = phys_to_table(pml4e & ADDR_MASK);
    uint64_t *bpdpt = (bpml4[top] & PTE_PRESENT) ? phys_to_table(bpml4[top] & ADDR_MASK) : 0;
    for (int i = 0; i < 512 && rc == 0; i++) {
        if (!(pdpt[i] & PTE_PRESENT)) continue;
        if (bpdpt && (bpdpt[i] & PTE_PRESENT) &&
            (pdpt[i] & ADDR_MASK) == (bpdpt[i] & ADDR_MASK)) continue;
        if (pdpt[i] & PTE_HUGE) continue;
        uint64_t *pd = phys_to_table(pdpt[i] & ADDR_MASK);
        for (int j = 0; j < 512 && rc == 0; j++) {
            if (!(pd[j] & PTE_PRESENT) || (pd[j] & PTE_HUGE)) continue;
            uint64_t *pt = phys_to_table(pd[j] & ADDR_MASK);
            for (int k = 0; k < 512; k++) {
                uint64_t e = pt[k];
                if (!(e & PTE_PRESENT) || !(e & PTE_USER)) continue;
                uint64_t phys = e & ADDR_MASK;
                uint64_t va = ((uint64_t)top << 39) | ((uint64_t)i << 30) |
                              ((uint64_t)j << 21) | ((uint64_t)k << 12);
                if (!pmm_refcountable(phys)) {
                    uint64_t nf = pmm_alloc_frame();
                    if (!nf) { rc = -1; break; }
                    uint8_t *s = hhdm(phys), *d = hhdm(nf);
                    memcpy(d, s, PAGE_SIZE);
                    if (vmm_map_to(child_cr3, va, nf, e & (PTE_WRITABLE | PTE_USER | PTE_NX)) != 0) { pmm_free_frame(nf); rc = -1; break; }
                    continue;
                }
                uint64_t flags = e & (PTE_USER | PTE_NX);
                pmm_addref(phys);
                if (e & PTE_WRITABLE) {
                    uint64_t expect = e;
                    uint64_t want   = (e & ~PTE_WRITABLE) | PTE_COW;
                    if (!__atomic_compare_exchange_n(&pt[k], &expect, want, 0,
                                                     __ATOMIC_ACQ_REL, __ATOMIC_RELAXED)) {
                        pmm_free_frame(phys);
                        if (++cas_retries < 64) { k--; continue; }
                        kprintf("[vmm] fork gave up write-protecting %lx after %d "
                                "contended attempts\n", va, cas_retries);
                        continue;
                    }
                    cas_retries = 0;
                }
                if (e & (PTE_WRITABLE | PTE_COW)) flags |= PTE_COW;
                if (vmm_map_to(child_cr3, va, phys, flags) != 0) {
                    pmm_free_frame(phys);
                    rc = -1; break;
                }
            }
        }
    }
    }
    __asm__ volatile("mov %0, %%cr3" : : "r"(cr3) : "memory");
    return rc;
}

static uint64_t walk_user_leaves(uint64_t cr3, vmm_wss_t *w, int clear) {
    cr3 &= ADDR_MASK;
    if (!cr3) return 0;
    uint64_t *pml4  = phys_to_table(cr3);
    uint64_t *bpml4 = phys_to_table(kernel_pml4);
    uint64_t pml4e = pml4[0];
    if (!(pml4e & PTE_PRESENT) || (pml4e & ADDR_MASK) == (bpml4[0] & ADDR_MASK)) return 0;
    uint64_t *pdpt  = phys_to_table(pml4e & ADDR_MASK);
    uint64_t *bpdpt = phys_to_table(bpml4[0] & ADDR_MASK);
    uint64_t n = 0;
    for (int i = 0; i < 512; i++) {
        if (!(pdpt[i] & PTE_PRESENT)) continue;
        if ((pdpt[i] & ADDR_MASK) == (bpdpt[i] & ADDR_MASK)) continue;
        if (pdpt[i] & PTE_HUGE) continue;
        uint64_t *pd = phys_to_table(pdpt[i] & ADDR_MASK);
        for (int j = 0; j < 512; j++) {
            if (!(pd[j] & PTE_PRESENT) || (pd[j] & PTE_HUGE)) continue;
            uint64_t *pt = phys_to_table(pd[j] & ADDR_MASK);
            for (int k = 0; k < 512; k++) {
                uint64_t e = pt[k];
                if (!(e & PTE_PRESENT) || !(e & PTE_USER)) continue;
                n++;
                if (clear) {
                    if (e & PTE_ACCESSED) pt[k] = e & ~PTE_ACCESSED;
                } else if (w) {
                    w->resident++;
                    if (e & PTE_ACCESSED) w->referenced++;
                    if (e & PTE_DIRTY)    w->dirty++;
                    if (e & PTE_WRITABLE) w->writable++;
                }
            }
        }
    }
    return n;
}

void vmm_wss(uint64_t cr3, vmm_wss_t *out) {
    if (!out) return;
    out->resident = out->referenced = out->dirty = out->writable = 0;
    walk_user_leaves(cr3, out, 0);
}

int vmm_clear_accessed(uint64_t cr3) {
    uint64_t n = walk_user_leaves(cr3, 0, 1);
    if ((cr3 & ADDR_MASK) == (read_cr3() & ADDR_MASK))
        __asm__ volatile("mov %%cr3, %%rax; mov %%rax, %%cr3" ::: "rax", "memory");
    return (int)n;
}

uint64_t vmm_pte_raw(uint64_t virt) {
    uint64_t *pml4 = phys_to_table(read_cr3() & ADDR_MASK);
    if (!(pml4[PML4_IDX(virt)] & PTE_PRESENT)) return 0;
    uint64_t *pdpt = phys_to_table(pml4[PML4_IDX(virt)] & ADDR_MASK);
    if (!(pdpt[PDPT_IDX(virt)] & PTE_PRESENT)) return 0;
    uint64_t *pd = phys_to_table(pdpt[PDPT_IDX(virt)] & ADDR_MASK);
    if (!(pd[PD_IDX(virt)] & PTE_PRESENT) || (pd[PD_IDX(virt)] & PTE_HUGE)) return 0;
    uint64_t *pt = phys_to_table(pd[PD_IDX(virt)] & ADDR_MASK);
    return pt[PT_IDX(virt)];
}
void vmm_set_raw(uint64_t virt, uint64_t pte) {
    uint64_t *pml4 = phys_to_table(read_cr3() & ADDR_MASK);
    if (!(pml4[PML4_IDX(virt)] & PTE_PRESENT)) return;
    uint64_t *pdpt = phys_to_table(pml4[PML4_IDX(virt)] & ADDR_MASK);
    if (!(pdpt[PDPT_IDX(virt)] & PTE_PRESENT)) return;
    uint64_t *pd = phys_to_table(pdpt[PDPT_IDX(virt)] & ADDR_MASK);
    if (!(pd[PD_IDX(virt)] & PTE_PRESENT)) return;
    uint64_t *pt = phys_to_table(pd[PD_IDX(virt)] & ADDR_MASK);
    pt[PT_IDX(virt)] = pte;
    invlpg(virt);
}

int vmm_map_huge(uint64_t virt, uint64_t phys, uint64_t flags) {
    uint64_t f = vmm_lock_take();
    uint64_t *pml4 = phys_to_table(read_cr3() & ADDR_MASK);
    uint64_t *pdpt = next_table(pml4, PML4_IDX(virt), flags);
    uint64_t *pd   = pdpt ? next_table(pdpt, PDPT_IDX(virt), flags) : 0;
    if (!pd) { vmm_lock_give(f); return -1; }

    pd[PD_IDX(virt)] = (phys & ~0x1FFFFFull) | PTE_PRESENT | PTE_HUGE | flags;
    invlpg(virt);
    vmm_lock_give(f);
    return 0;
}

void vmm_unmap(uint64_t virt) {
    uint64_t f = vmm_lock_take();
    uint64_t *pml4 = phys_to_table(read_cr3() & ADDR_MASK);
    if (!(pml4[PML4_IDX(virt)] & PTE_PRESENT)) { vmm_lock_give(f); return; }
    uint64_t *pdpt = phys_to_table(pml4[PML4_IDX(virt)] & ADDR_MASK);
    if (!(pdpt[PDPT_IDX(virt)] & PTE_PRESENT)) { vmm_lock_give(f); return; }
    uint64_t *pd = phys_to_table(pdpt[PDPT_IDX(virt)] & ADDR_MASK);
    if (!(pd[PD_IDX(virt)] & PTE_PRESENT)) { vmm_lock_give(f); return; }
    uint64_t *pt = phys_to_table(pd[PD_IDX(virt)] & ADDR_MASK);

    pt[PT_IDX(virt)] = 0;
    invlpg(virt);
    vmm_lock_give(f);
}

void vmm_unmap_huge(uint64_t virt) {
    uint64_t f = vmm_lock_take();
    uint64_t *pml4 = phys_to_table(read_cr3() & ADDR_MASK);
    if (!(pml4[PML4_IDX(virt)] & PTE_PRESENT)) { vmm_lock_give(f); return; }
    uint64_t *pdpt = phys_to_table(pml4[PML4_IDX(virt)] & ADDR_MASK);
    if (!(pdpt[PDPT_IDX(virt)] & PTE_PRESENT)) { vmm_lock_give(f); return; }
    uint64_t *pd = phys_to_table(pdpt[PDPT_IDX(virt)] & ADDR_MASK);
    pd[PD_IDX(virt)] = 0;
    invlpg(virt);
    vmm_lock_give(f);
}

uint64_t vmm_pt_phys_in(uint64_t cr3, uint64_t virt) {
    uint64_t *pml4 = phys_to_table(cr3 & ADDR_MASK);
    if (!(pml4[PML4_IDX(virt)] & PTE_PRESENT)) return 0;
    uint64_t *pdpt = phys_to_table(pml4[PML4_IDX(virt)] & ADDR_MASK);
    if (!(pdpt[PDPT_IDX(virt)] & PTE_PRESENT) || (pdpt[PDPT_IDX(virt)] & PTE_HUGE)) return 0;
    uint64_t *pd = phys_to_table(pdpt[PDPT_IDX(virt)] & ADDR_MASK);
    uint64_t e = pd[PD_IDX(virt)];
    if (!(e & PTE_PRESENT) || (e & PTE_HUGE)) return 0;
    return e & ADDR_MASK;
}

static volatile int g_tlb_gaveup;
static volatile unsigned long g_tlb_shootdowns;

unsigned long vmm_tlb_shootdown_count(void) { return g_tlb_shootdowns; }

static volatile unsigned char g_tlb_owed[32];

static inline int tlb_me(void) { return (int)(smp_current_cpu() & 31); }

static void tlb_discharge(void) {
    int me = tlb_me();
    if (!g_tlb_owed[me]) return;
    g_tlb_owed[me] = 0;
    uint64_t c = read_cr3();
    __asm__ volatile("mov %0, %%cr3" : : "r"(c) : "memory");
}
static int tlb_others_owing(void) {
    int me = tlb_me(), n = smp_cpu_count > 32 ? 32 : smp_cpu_count, k = 0;
    for (int c = 0; c < n; c++) if (c != me && g_tlb_owed[c]) k++;
    return k;
}

void vmm_tlb_shootdown_ack(void) { tlb_discharge(); }
void vmm_tlb_discharge(void) { tlb_discharge(); }

static int tlb_shootdown_inner(int send_ipi, int spin_budget) {
    if (smp_cpu_count <= 1) return 1;
    int others = smp_cpu_count - 1;
    static volatile int lock;
    while (__atomic_exchange_n(&lock, 1, __ATOMIC_ACQUIRE)) {
        tlb_discharge();
        __asm__ volatile("pause");
    }
    tlb_discharge();
    {
        int me = tlb_me(), n = smp_cpu_count;
        if (n > 32) n = 32;
        for (int c = 0; c < n; c++) if (c != me) g_tlb_owed[c] = 1;
    }
    (void)others;
    __atomic_add_fetch(&g_tlb_shootdowns, 1, __ATOMIC_RELAXED);
    if (send_ipi) smp_send_tlb_shootdown_ipi();
    for (int spin = 0; spin < spin_budget && tlb_others_owing() > 0; spin++)
        __asm__ volatile("pause");
    int left = tlb_others_owing();
    if (left > 0 && send_ipi && !g_tlb_gaveup) {
        g_tlb_gaveup = 1;
        kprintf("[vmm] TLB shootdown timed out waiting for %d core(s) -- they still OWE a flush "
                "and will take it on their next kernel entry or timer tick\n", left);
    }
    int acked = (left == 0);
    __atomic_store_n(&lock, 0, __ATOMIC_RELEASE);
    return acked;
}
/* About 80 ms. A virtual CPU can lose its host CPU for tens of milliseconds, and giving up makes the caller leak a page. */
#define SHOOTDOWN_SPINS 2000000
int vmm_tlb_shootdown(void) { return tlb_shootdown_inner(1, SHOOTDOWN_SPINS); }

int vmm_tlb_selftest(void) {
    int fails = 0;
    if (smp_cpu_count <= 1) {
        kprintf("[tlbtest] single core: nothing to shoot down (skipped)\n");
        kprintf("[tlbtest] TLBSELFTEST PASSED (0 check(s), uniprocessor)\n");
        return 0;
    }
    tlb_discharge();
    if (g_tlb_owed[tlb_me()]) { kprintf("[tlbtest] FAIL a discharged core still owes a flush\n"); fails++; }
    else kprintf("[tlbtest] ok   a discharged core owes nothing\n");

    g_tlb_owed[tlb_me()] = 1;
    vmm_tlb_discharge();
    if (g_tlb_owed[tlb_me()]) { kprintf("[tlbtest] FAIL vmm_tlb_discharge did not clear this core's debt\n"); fails++; }
    else kprintf("[tlbtest] ok   vmm_tlb_discharge pays this core's own debt\n");

    int acked = tlb_shootdown_inner(0 , 2000);
    if (acked) { kprintf("[tlbtest] FAIL a shootdown with no IPI reported success\n"); fails++; }
    else kprintf("[tlbtest] ok   a shootdown nobody answered reports failure, not success\n");
    int still_owed = 0, me = tlb_me(), n = smp_cpu_count > 32 ? 32 : smp_cpu_count;
    for (int c = 0; c < n; c++) if (c != me && g_tlb_owed[c]) still_owed++;
    if (still_owed != n - 1) {
        kprintf("[tlbtest] FAIL only %d of %d non-acking core(s) still owe a flush -- "
                "the timeout CANCELLED the obligation it promised to keep\n", still_owed, n - 1);
        fails++;
    } else {
        kprintf("[tlbtest] ok   all %d non-acking core(s) still owe a flush after the timeout\n", still_owed);
    }
    if (fails) kprintf("[tlbtest] TLBSELFTEST FAILED (%d)\n", fails);
    else       kprintf("[tlbtest] TLBSELFTEST PASSED (4 checks)\n");
    return fails;
}

int vmm_protect(uint64_t virt, uint64_t flags) {
    uint64_t f = vmm_lock_take();
    uint64_t *pml4 = phys_to_table(read_cr3() & ADDR_MASK);
    if (!(pml4[PML4_IDX(virt)] & PTE_PRESENT)) { vmm_lock_give(f); return -1; }
    uint64_t *pdpt = phys_to_table(pml4[PML4_IDX(virt)] & ADDR_MASK);
    if (!(pdpt[PDPT_IDX(virt)] & PTE_PRESENT)) { vmm_lock_give(f); return -1; }
    uint64_t *pd = phys_to_table(pdpt[PDPT_IDX(virt)] & ADDR_MASK);
    if (!(pd[PD_IDX(virt)] & PTE_PRESENT) || (pd[PD_IDX(virt)] & PTE_HUGE)) { vmm_lock_give(f); return -1; }
    uint64_t *pt = phys_to_table(pd[PD_IDX(virt)] & ADDR_MASK);
    uint64_t e = pt[PT_IDX(virt)];
    if (!(e & PTE_PRESENT)) { vmm_lock_give(f); return -1; }
    uint64_t keep = e & (PTE_COW | PTE_DIRTY | PTE_ACCESSED);
    uint64_t nf = flags;
    if (keep & PTE_COW) nf &= ~PTE_WRITABLE;
    pt[PT_IDX(virt)] = (e & ADDR_MASK) | PTE_PRESENT | nf | keep;
    invlpg(virt);
    vmm_lock_give(f);
    return 0;
}

static int vmm_split_huge(uint64_t virt) {
    uint64_t *pml4 = phys_to_table(read_cr3() & ADDR_MASK);
    if (!(pml4[PML4_IDX(virt)] & PTE_PRESENT)) return -1;
    uint64_t *pdpt = phys_to_table(pml4[PML4_IDX(virt)] & ADDR_MASK);
    if (!(pdpt[PDPT_IDX(virt)] & PTE_PRESENT) || (pdpt[PDPT_IDX(virt)] & PTE_HUGE)) return -1;
    uint64_t *pd = phys_to_table(pdpt[PDPT_IDX(virt)] & ADDR_MASK);
    uint64_t e = pd[PD_IDX(virt)];
    if (!(e & PTE_PRESENT)) return -1;
    if (!(e & PTE_HUGE))    return 0;

    uint64_t base   = e & ~0x1FFFFFull;
    uint64_t lflags = e & (PTE_WRITABLE | PTE_USER | PTE_NX | PTE_PCD | PTE_PWT);
    uint64_t ptphys = pmm_alloc_frame();
    if (!ptphys) return -1;
    uint64_t *pt = phys_to_table(ptphys);
    for (int i = 0; i < 512; i++)
        pt[i] = (base + (uint64_t)i * PAGE_SIZE) | PTE_PRESENT | lflags;
    pd[PD_IDX(virt)] = ptphys | PTE_PRESENT | PTE_WRITABLE;
    uint64_t hbase = virt & ~0x1FFFFFull;
    for (uint64_t off = 0; off < 0x200000; off += PAGE_SIZE) invlpg(hbase + off);
    return 0;
}

#define KSTACK_WIN_BASE 0xFFFF904000000000ull
#define KSTACK_WIN_END  0xFFFF908000000000ull
static volatile uint64_t kstack_next = KSTACK_WIN_BASE;

void *kstack_alloc(uint64_t size) {
    uint64_t pages = (size + PAGE_SIZE - 1) / PAGE_SIZE;
    if (!pages) return 0;
    uint64_t total = (pages + 2) * PAGE_SIZE;
    uint64_t guard_lo = __atomic_fetch_add(&kstack_next, total, __ATOMIC_SEQ_CST);
    if (guard_lo + total > KSTACK_WIN_END) return 0;
    uint64_t base = guard_lo + PAGE_SIZE;
    uint64_t end  = base + pages * PAGE_SIZE;
    for (uint64_t v = base; v < end; v += PAGE_SIZE) {
        uint64_t frame = pmm_alloc_frame();
        if (!frame || vmm_map(v, frame, PTE_WRITABLE | PTE_NX) != 0) {
            if (frame) pmm_free_frame(frame);
            for (uint64_t u = base; u < v; u += PAGE_SIZE) {
                uint64_t p = vmm_translate(u);
                vmm_unmap(u);
                if (p) pmm_free_frame(p);
            }
            return 0;
        }
    }
    return (void *)base;
}

void kstack_free(void *stackbase, uint64_t size) {
    if (!stackbase) return;
    uint64_t pages = (size + PAGE_SIZE - 1) / PAGE_SIZE;
    uint64_t base  = (uint64_t)stackbase;
    for (uint64_t v = base; v < base + pages * PAGE_SIZE; v += PAGE_SIZE) {
        uint64_t p = vmm_translate(v);
        vmm_unmap(v);
        if (p) pmm_free_frame(p);
    }
}

int kstack_is_guard(uint64_t addr) {
    return addr >= KSTACK_WIN_BASE && addr < KSTACK_WIN_END;
}

void kstack_selftest(void) {
    uint64_t sz = 16384;
    void *s = kstack_alloc(sz);
    if (!s) { kprintf("[ !! ] guarded kernel stacks: self-test alloc failed\n"); return; }
    uint64_t base = (uint64_t)s;
    int lo_guard = (vmm_translate(base - PAGE_SIZE) == 0);
    int hi_guard = (vmm_translate(base + sz) == 0);
    int mapped   = (vmm_translate(base) != 0) && (vmm_translate(base + sz - PAGE_SIZE) != 0);
    kstack_free(s, sz);
    int ok = lo_guard && hi_guard && mapped;
    kprintf("[ %s ] guarded kernel task stacks: usable mapped=%d, guard pages unmapped lo=%d hi=%d\n",
            ok ? "ok" : "!!", mapped, lo_guard, hi_guard);
}

void vmm_harden_kernel(void) {
    extern char _kimage_start[], _srodata[], _sdata[], kernel_end[];
    extern char _jitexec_start[], _jitexec_end[];
    uint64_t text_s = (uint64_t)_kimage_start;
    uint64_t ro_s   = (uint64_t)_srodata;
    uint64_t data_s = (uint64_t)_sdata;
    uint64_t end    = ((uint64_t)kernel_end + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t jit_s  = (uint64_t)_jitexec_start;
    uint64_t jit_e  = (uint64_t)_jitexec_end;

    for (uint64_t v = text_s & ~0x1FFFFFull; v < end; v += 0x200000)
        vmm_split_huge(v);

    for (uint64_t v = text_s; v < ro_s;   v += PAGE_SIZE) vmm_protect(v, 0);
    for (uint64_t v = ro_s;   v < data_s; v += PAGE_SIZE) vmm_protect(v, PTE_NX);
    for (uint64_t v = data_s; v < end;    v += PAGE_SIZE) vmm_protect(v, PTE_WRITABLE | PTE_NX);

    for (uint64_t v = jit_s;  v < jit_e;  v += PAGE_SIZE) vmm_protect(v, PTE_WRITABLE);

    extern char stack_guard[];
    vmm_unmap((uint64_t)stack_guard);

    uint64_t te = vmm_pte_raw(text_s), re = vmm_pte_raw(ro_s), de = vmm_pte_raw(data_s);
    kprintf("[ ok ] W^X: .text=%s .rodata=%s .data/.bss=%s (kernel image %lu KiB)\n",
            ((te & PTE_PRESENT) && !(te & PTE_WRITABLE) && !(te & PTE_NX)) ? "RO+X"  : "BAD",
            ((re & PTE_PRESENT) && !(re & PTE_WRITABLE) &&  (re & PTE_NX)) ? "RO+NX" : "BAD",
            ((de & PTE_PRESENT) &&  (de & PTE_WRITABLE) &&  (de & PTE_NX)) ? "RW+NX" : "BAD",
            (unsigned long)((end - text_s) / 1024));
    kprintf("[ ok ] stack guard: boot-stack guard page %s\n",
            (vmm_pte_raw((uint64_t)stack_guard) & PTE_PRESENT) ? "MAPPED (BAD)" : "unmapped");

    __asm__ volatile("mov %%cr3, %%rax; mov %%rax, %%cr3" ::: "rax", "memory");
}

uint64_t vmm_translate_in(uint64_t cr3, uint64_t virt) {
    uint64_t *pml4 = phys_to_table(cr3 & ADDR_MASK);
    if (!(pml4[PML4_IDX(virt)] & PTE_PRESENT)) return 0;
    uint64_t *pdpt = phys_to_table(pml4[PML4_IDX(virt)] & ADDR_MASK);
    if (!(pdpt[PDPT_IDX(virt)] & PTE_PRESENT)) return 0;
    uint64_t *pd = phys_to_table(pdpt[PDPT_IDX(virt)] & ADDR_MASK);
    if (!(pd[PD_IDX(virt)] & PTE_PRESENT)) return 0;
    if (pd[PD_IDX(virt)] & PTE_HUGE)
        return (pd[PD_IDX(virt)] & ~0x1FFFFFull) | (virt & 0x1FFFFF);
    uint64_t *pt = phys_to_table(pd[PD_IDX(virt)] & ADDR_MASK);
    if (!(pt[PT_IDX(virt)] & PTE_PRESENT)) return 0;
    return (pt[PT_IDX(virt)] & ADDR_MASK) | (virt & 0xFFF);
}

uint64_t vmm_pte_in(uint64_t cr3, uint64_t virt) {
    uint64_t *pml4 = phys_to_table(cr3 & ADDR_MASK);
    if (!(pml4[PML4_IDX(virt)] & PTE_PRESENT)) return 0;
    uint64_t *pdpt = phys_to_table(pml4[PML4_IDX(virt)] & ADDR_MASK);
    if (!(pdpt[PDPT_IDX(virt)] & PTE_PRESENT)) return 0;
    uint64_t *pd = phys_to_table(pdpt[PDPT_IDX(virt)] & ADDR_MASK);
    if (!(pd[PD_IDX(virt)] & PTE_PRESENT)) return 0;
    if (pd[PD_IDX(virt)] & PTE_HUGE) return pd[PD_IDX(virt)];
    uint64_t *pt = phys_to_table(pd[PD_IDX(virt)] & ADDR_MASK);
    return pt[PT_IDX(virt)];
}

int vmm_set_pte_in(uint64_t cr3, uint64_t virt, uint64_t pte) {
    uint64_t *pml4 = phys_to_table(cr3 & ADDR_MASK);
    if (!(pml4[PML4_IDX(virt)] & PTE_PRESENT)) return -1;
    uint64_t *pdpt = phys_to_table(pml4[PML4_IDX(virt)] & ADDR_MASK);
    if (!(pdpt[PDPT_IDX(virt)] & PTE_PRESENT)) return -1;
    uint64_t *pd = phys_to_table(pdpt[PDPT_IDX(virt)] & ADDR_MASK);
    if (!(pd[PD_IDX(virt)] & PTE_PRESENT) || (pd[PD_IDX(virt)] & PTE_HUGE)) return -1;
    uint64_t *pt = phys_to_table(pd[PD_IDX(virt)] & ADDR_MASK);
    pt[PT_IDX(virt)] = pte;
    return 0;
}

uint64_t vmm_translate(uint64_t virt) {
    uint64_t *pml4 = phys_to_table(read_cr3() & ADDR_MASK);
    if (!(pml4[PML4_IDX(virt)] & PTE_PRESENT)) return 0;
    uint64_t *pdpt = phys_to_table(pml4[PML4_IDX(virt)] & ADDR_MASK);
    if (!(pdpt[PDPT_IDX(virt)] & PTE_PRESENT)) return 0;
    uint64_t *pd = phys_to_table(pdpt[PDPT_IDX(virt)] & ADDR_MASK);
    if (!(pd[PD_IDX(virt)] & PTE_PRESENT)) return 0;
    if (pd[PD_IDX(virt)] & PTE_HUGE)
        return (pd[PD_IDX(virt)] & ~0x1FFFFFull) | (virt & 0x1FFFFF);
    uint64_t *pt = phys_to_table(pd[PD_IDX(virt)] & ADDR_MASK);
    if (!(pt[PT_IDX(virt)] & PTE_PRESENT)) return 0;
    return (pt[PT_IDX(virt)] & ADDR_MASK) | (virt & 0xFFF);
}

static int user_page_present(uint64_t v) {
    for (int attempt = 0; attempt < 2; attempt++) {
        uint64_t *pml4 = phys_to_table(read_cr3() & ADDR_MASK);
        uint64_t e = pml4[PML4_IDX(v)];
        if (!(e & PTE_PRESENT)) { if (attempt == 0 && app_fault_handle(v, 0)) continue; return 0; }
        if (!(e & PTE_USER)) return 0;
        uint64_t *pdpt = phys_to_table(e & ADDR_MASK);
        e = pdpt[PDPT_IDX(v)];
        if (!(e & PTE_PRESENT)) { if (attempt == 0 && app_fault_handle(v, 0)) continue; return 0; }
        if (!(e & PTE_USER)) return 0;
        if (e & PTE_HUGE) return 1;
        uint64_t *pd = phys_to_table(e & ADDR_MASK);
        e = pd[PD_IDX(v)];
        if (!(e & PTE_PRESENT)) { if (attempt == 0 && app_fault_handle(v, 0)) continue; return 0; }
        if (!(e & PTE_USER)) return 0;
        if (e & PTE_HUGE) return 1;
        uint64_t *pt = phys_to_table(e & ADDR_MASK);
        e = pt[PT_IDX(v)];
        if (!(e & PTE_PRESENT)) { if (attempt == 0 && app_fault_handle(v, 0)) continue; return 0; }
        if (!(e & PTE_USER)) return 0;
        if ((e & PTE_COW) && !(e & PTE_WRITABLE) && attempt == 0) {
            if (app_fault_handle(v, 0x7)) continue;
        }
        return 1;
    }
    return 0;
}

int vmm_user_ok(uint64_t ptr, uint64_t len) {
    if (len == 0) return 1;
    uint64_t end = ptr + len;
    if (end < ptr) return 0;
    for (uint64_t v = ptr & ~(uint64_t)(PAGE_SIZE - 1); v < end; v += PAGE_SIZE)
        if (!user_page_present(v)) return 0;
    return 1;
}

int vmm_user_str_ok(uint64_t ptr, uint64_t max) {
    uint64_t scanned = 0;
    while (scanned < max) {
        uint64_t page = (ptr + scanned) & ~(uint64_t)(PAGE_SIZE - 1);
        if (!vmm_user_ok(page, PAGE_SIZE)) return 0;
        for (uint64_t a = ptr + scanned; a < page + PAGE_SIZE && scanned < max; a++, scanned++)
            if (*(const char *)a == 0) return 1;
    }
    return 0;
}

void vmm_init(void) {
    kernel_pml4 = read_cr3() & ADDR_MASK;
    uint64_t span = pmm_span_bytes();
    for (uint64_t phys = 0; phys < span; phys += 0x200000)
        vmm_map_huge(HHDM_BASE + phys, phys, PTE_WRITABLE);
    g_hhdm_ready = 1;
}

void vmm_hhdm_selftest(void) {
    uint64_t span = pmm_span_bytes(), total = pmm_total_bytes();
    if (span <= total) {
        kprintf("HHDMSELF: SKIP (no PCI hole on this machine: span %lu MiB == RAM %lu MiB, so "
                "the bug this guards cannot be reproduced here)\n",
                (unsigned long)(span >> 20), (unsigned long)(total >> 20));
        return;
    }
    uint64_t probe[3];
    probe[0] = total;
    probe[1] = span - PAGE_SIZE;
    probe[2] = total + ((span - total) / 2);
    int bad = 0;
    for (int i = 0; i < 3; i++) {
        if (!vmm_translate(HHDM_BASE + (probe[i] & ~(uint64_t)0xFFF))) {
            kprintf("HHDMSELF: physical %lu MiB has NO HHDM mapping\n",
                    (unsigned long)(probe[i] >> 20));
            bad = 1;
        }
    }
    kprintf("HHDMSELF: span %lu MiB, RAM %lu MiB, %lu MiB of frames live above the reported "
            "total -- %s\n",
            (unsigned long)(span >> 20), (unsigned long)(total >> 20),
            (unsigned long)((span - total) >> 20),
            bad ? "FAILED: the allocator can return a frame the kernel cannot touch"
                : "PASSED: every frame in the span is reachable through the HHDM");
}
