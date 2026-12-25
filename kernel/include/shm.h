#pragma once
#include <stdint.h>

int shm_get(const char *name, uint64_t size, uint64_t **frames, int *npages);
int shm_format(char *out, int max);
int shm_unlink(const char *name);
uint64_t shm_max_bytes(void);
