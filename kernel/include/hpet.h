#pragma once
#include <stdint.h>

void     hpet_init(void);
int      hpet_present(void);
uint64_t hpet_hz(void);
uint64_t hpet_counter(void);
uint64_t hpet_ns(void);
