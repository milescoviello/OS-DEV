#pragma once
#include <stdint.h>

struct registers;

void linux_abi_init_this_cpu(void);

void linux_abi_set_kernel_rsp(int cpu, uint64_t rsp);

void linux_abi_selftest(void);

uint64_t lx_spawn_stack_dyn(const void *image, uint64_t base, uint64_t entry,
                            uint64_t interp_base,
                            uint64_t stack_top, uint64_t stack_bottom,
                            const char *const *argv, const char *const *envp);
uint64_t lx_spawn_stack(const void *image, uint64_t base, uint64_t entry,
                        uint64_t stack_top, uint64_t stack_bottom,
                        const char *const *argv, const char *const *envp);

extern int g_lx_mmap_trace;
extern int g_lx_systrace;
void lx_trace_dump(const char *why);
void lx_watch_fd(int fd);
void lx_fatal_record(int pid, int sig);
int  lx_fatal_signal(int *pid);
unsigned long lx_path_truncations(void);
void lx_trace_dump_last(const char *why, unsigned long want);
void lx_trace_dump_fault(void);
void lx_trace_dump_addr(const char *why, unsigned long addr);
void lx_user_backtrace(struct registers *r);
unsigned long lx_syscalls_made(void);
const char *lx_syscall_name(unsigned long nr);
void lx_trace_dump_pid(const char *why, unsigned long want, int only_pid);
void lx_trace_dump_tid(const char *why, unsigned long want, int only_tid);
void lx_ring_top(void);
