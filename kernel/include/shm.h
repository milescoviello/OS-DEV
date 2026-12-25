#pragma once
#include <stdint.h>

int shm_get(const char *name, uint64_t size, uint64_t **frames, int *npages);
void shm_selftest(void);
