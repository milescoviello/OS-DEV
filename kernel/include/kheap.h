#pragma once
#include <stddef.h>
#include <stdint.h>

void  kheap_init(void);
void *kmalloc(size_t size);
void *kzalloc(size_t size);
void  kfree(void *ptr);

void  kheap_kasan_stats(uint64_t *overflows, uint64_t *checks);
