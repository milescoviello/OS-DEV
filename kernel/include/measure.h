#pragma once
#include <stdint.h>

#define MEASURE_NPCR 4
#define PCR_KERNEL   0
#define PCR_APPS     1

void measure_init(void);

void measure_extend(int pcr, const void *data, uint64_t len, const char *name);

int  measure_format(char *out, int max);
