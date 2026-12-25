#pragma once
#include <stdint.h>

struct rtc_time { int year, month, day, hour, min, sec; };

void     rtc_now(struct rtc_time *t);
void     rtc_selftest(void);
