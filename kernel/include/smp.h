#pragma once

extern int smp_cpu_count;
extern int smp_selftest_cores;
extern int smp_selftest_ok;

void smp_init(void);
int  smp_current_cpu(void);
void smp_tlb_shootdown_selftest(void);
