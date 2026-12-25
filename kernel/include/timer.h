#pragma once
#include <stdint.h>

void     timer_init(void);
void     timer_calibrate_tsc(void);
uint64_t timer_ticks(void);
uint64_t timer_ms(void);
uint64_t timer_ns(void);
uint64_t timer_res_ns(void);
uint64_t timer_cycles_per_ms(void);
uint32_t timer_hz(void);
void     timer_wait(uint64_t ticks);
