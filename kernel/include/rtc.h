#pragma once
#include <stdint.h>

struct rtc_time { int year, month, day, hour, min, sec; };

void     rtc_now(struct rtc_time *t);
void     rtc_set(const struct rtc_time *t);
uint32_t rtc_unix(void);
void     rtc_selftest(void);
