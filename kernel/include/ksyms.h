#pragma once

struct ksym { unsigned long addr; const char *name; };
extern const struct ksym ksyms[];
extern const int ksyms_count;

void backtrace(unsigned long rip, unsigned long rbp);
