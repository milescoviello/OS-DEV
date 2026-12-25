#pragma once
#include <stdint.h>

#define PAGE_SIZE 4096

void     pmm_init(uint64_t multiboot_info_phys);
uint64_t pmm_alloc_frame(void);
void     pmm_free_frame(uint64_t phys);
uint64_t pmm_alloc_contiguous(uint64_t n, uint64_t align);
void     pmm_free_contiguous(uint64_t phys, uint64_t n);
void     pmm_addref(uint64_t phys);
int      pmm_refcount(uint64_t phys);
int      pmm_refcountable(uint64_t phys);

uint64_t pmm_total_bytes(void);
uint64_t pmm_free_bytes(void);
uint64_t pmm_span_bytes(void);
