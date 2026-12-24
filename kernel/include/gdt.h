#pragma once
#include <stdint.h>

#define KERNEL_CS  0x08
#define KERNEL_DS  0x10
#define USER_CS    (0x18 | 3)
#define USER_DS    (0x20 | 3)

void gdt_init(void);
void gdt_load_ap(void);
void tss_set_rsp0(uint64_t rsp0);
