#pragma once

struct ksym { unsigned long addr; const char *name; };
extern const struct ksym ksyms[];
extern const int ksyms_count;

const char *ksym_lookup(unsigned long addr, unsigned long *off_out);
unsigned long ksym_addr(const char *name);
void backtrace(unsigned long rip, unsigned long rbp);
