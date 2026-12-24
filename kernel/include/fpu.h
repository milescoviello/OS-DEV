#pragma once
#include <stdint.h>

void     fpu_init(void);
void     fpu_init_ap(void);
int      fpu_enable_xsave(void);
uint64_t fpu_xcr0(void);
uint32_t fpu_xsave_size(void);
void     fpu_save(void *area);
void     fpu_restore(const void *area);
void     fpu_xsave_to(void *area);
void     fpu_xrstor_from(const void *area);
void     fpu_xsave_template(void *area);
