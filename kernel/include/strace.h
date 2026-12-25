#pragma once
#include <stdint.h>

void strace_record(int pid, const char *name, uint64_t a, uint64_t b, uint64_t c, uint64_t ret);

int  strace_format(int pid, char *buf, int max);
