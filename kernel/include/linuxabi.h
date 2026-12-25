#pragma once

void linux_set_up_this_cpu(void);

void lx_syscall_top(int most);
void lx_syscall_time_top(int most);
unsigned long lx_syscalls_made(void);
int  lx_fatal_signal(int *pid);
void lx_trace_dump_last(const char *why, unsigned long want);
void lx_trace_dump_pid(const char *why, unsigned long want, int only_pid);
void linux_report_naps(void);

extern int g_poll_trace;
