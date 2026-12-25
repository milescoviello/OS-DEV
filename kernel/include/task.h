#pragma once
#include <stdint.h>

typedef enum { TASK_READY, TASK_RUNNING, TASK_BLOCKED, TASK_DEAD, TASK_STOPPED } task_state_t;

struct registers;

typedef struct task {
    uint64_t      rsp;
    struct task  *next;
    uint64_t      stack_base;
    uint64_t      kstack_top;
    uint64_t      cr3;
    void         *proc;
    int           id;
    task_state_t  state;
    uint8_t      *fxbuf;
    char         name[16];
    uint64_t      run_ms;
    uint64_t      last_in;
    uint64_t      nswitch;
    volatile int  in_kernel;
    int           locks;
    volatile int  stop_pending;
    uint64_t      utime_ms;
    uint64_t      stime_ms;
    uint64_t      nvcsw;
    uint64_t      nivcsw;
    uint64_t      rq_wait_ms;
    uint64_t      ready_since;
    uint64_t      wchan;
    uint64_t      vruntime;
    uint32_t      weight;
    int           nice;
    int           policy;
    int           rt_priority;
    int           rt_ticks;
    uint64_t      wake_at;
    int           off_cpu;
    int           fault_depth;
    int           wake_pending;
    struct registers *uframe;
    uint64_t      fs_base;
    uint64_t      fs_stamp;
    int           fs_core;
    uint64_t      robust;
    uint64_t      clear_child_tid;
    uint64_t      sig_pending;
    uint64_t      sig_blocked;
    void         *sig_saved;
    uint64_t      sig_uctx;
    uint64_t      sig_alt_base, sig_alt_size;
    uint64_t      sig_q_value;
    int           sig_q_code;
    int           sig_in;
    uint64_t      sig_entry_rsp;
    int           pin_core;
    int           is_floor;
    uint32_t      affinity;
    uint64_t      lx_fault_addr, lx_fault_err, lx_fault_trapno, lx_fault_cr2;
    int           lx_fault_code, lx_fault_signo, lx_fault_valid;
    uint64_t      lx_frame_mask;
    int           lx_frame_mask_set;
} task_t;

void    sched_init(void);
task_t *task_create(void (*entry)(void), uint64_t cr3, void *proc);
task_t *task_create_stack(void (*entry)(void), uint64_t cr3, void *proc, int stack_size);
void    task_yield(void);
void    task_exit(void);
int     task_current_id(void);
void    task_block(void);
void    task_block_timeout(uint64_t deadline_ms);
void    task_sleep_ms(uint64_t ms);
uint64_t task_stack_low_water(const char **who, uint64_t *total);
void    task_set_name(const char *n);
const char *task_name_of(task_t *t);
void task_fs_base_selftest(void);
void    task_fs_base_live(uint64_t *live, uint64_t *cached, int *core);
void    task_fs_base_last(int *tid, uint64_t *seq, uint64_t *now);
int     task_count(void);
void     sched_selftest(void);
void     fpu_xsave_arm(void);

typedef struct { int id; int state; void *proc; uint64_t run_ms; uint64_t nswitch; uint64_t rq_wait_ms; uint64_t wchan; int nice; int policy; int rt_priority; } task_info_t;
void     idle_hlt(void);
int     task_set_nice(int nice);
void lock_selftest(void);
