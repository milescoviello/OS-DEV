#pragma once
#include <stdint.h>

int  swap_active(void);
int  swap_out(uint64_t phys);
int  swap_in(int slot, uint64_t phys);
void swap_release(int slot);
int  swap_format(char *out, int max);
