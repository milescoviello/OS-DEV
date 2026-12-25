#pragma once
#include <stdint.h>
#include "pmm.h"

#define PTE_PRESENT   (1ull << 0)
#define PTE_WRITABLE  (1ull << 1)
#define PTE_USER      (1ull << 2)
#define PTE_PWT       (1ull << 3)
#define PTE_PCD       (1ull << 4)
#define PTE_ACCESSED  (1ull << 5)
#define PTE_DIRTY     (1ull << 6)
#define PTE_HUGE      (1ull << 7)
#define PTE_NX        (1ull << 63)

#define HHDM_BASE 0xFFFF800000000000ull

#define KERNEL_VMA 0xFFFFFFFF80000000ull
static inline uint64_t kvirt_to_phys(const void *v) { return (uint64_t)(uintptr_t)v - KERNEL_VMA; }

void     vmm_init(void);
int      vmm_map(uint64_t virt, uint64_t phys, uint64_t flags);

uint64_t vmm_create_address_space(void);
void     vmm_destroy_address_space(uint64_t cr3);
int      vmm_map_to(uint64_t pml4_phys, uint64_t virt, uint64_t phys, uint64_t flags);
int      vmm_map_huge(uint64_t virt, uint64_t phys, uint64_t flags);
void     vmm_unmap(uint64_t virt);
uint64_t vmm_translate(uint64_t virt);
uint64_t vmm_translate_in(uint64_t cr3, uint64_t virt);
uint64_t vmm_pte_in(uint64_t cr3, uint64_t virt);
int      vmm_set_pte_in(uint64_t cr3, uint64_t virt, uint64_t pte);
void     vmm_unmap_huge(uint64_t virt);
uint64_t vmm_pt_phys_in(uint64_t cr3, uint64_t virt);
int      vmm_fork_cow(uint64_t child_cr3);
int      vmm_protect(uint64_t virt, uint64_t flags);
void     vmm_harden_kernel(void);

void    *kstack_alloc(uint64_t size);
void     kstack_free(void *stackbase, uint64_t size);
void     kstack_selftest(void);
void     vmm_hhdm_selftest(void);
int      vmm_user_ok(uint64_t ptr, uint64_t len);
int      vmm_user_str_ok(uint64_t ptr, uint64_t max);

typedef struct { uint64_t resident, referenced, dirty, writable; } vmm_wss_t;
void     vmm_wss(uint64_t cr3, vmm_wss_t *out);
int      vmm_clear_accessed(uint64_t cr3);

#define PTE_SWAP (1ull << 9)
#define PTE_COW  (1ull << 10)
void vmm_invlpg_one(uint64_t virt);
#define PTE_ADDR_MASK 0x000FFFFFFFFFF000ull
uint64_t vmm_pte_raw(uint64_t virt);
void     vmm_set_raw(uint64_t virt, uint64_t pte);

static inline void *hhdm(uint64_t phys) { return (void *)(HHDM_BASE + phys); }
static inline uint64_t hhdm_phys(const void *v) { return (uint64_t)(uintptr_t)v - HHDM_BASE; }

static inline void *dma_alloc_page(void) {
    uint64_t f = pmm_alloc_frame();
    return f ? hhdm(f) : 0;
}

int      vmm_tlb_shootdown(void);
void     vmm_tlb_discharge(void);
unsigned long vmm_tlb_shootdown_count(void);
int      vmm_tlb_selftest(void);
