#pragma once
#include <stdint.h>
#include "app.h"
#include "bpf.h"
#include "interrupts.h"
#include "task.h"
#include "vfs.h"

#define MAX_APPS 32
#define USTACK_BASE  0x50000000ull
#define USTACK_PAGES 4097
#define USTACK_EAGER 64

#define UHEAP_BASE   0x48000000ull
#define UHEAP_LIMIT  USTACK_BASE

struct app {
    int         used;
    int         pid;
    task_t     *task;
#define APP_MAXTHREAD 192
    task_t     *thr[APP_MAXTHREAD];
    const char *title;
    char        titlebuf[24];
    char        exe_path[VFS_PATH_MAX];
    uint64_t cr3, entry, ustack;
    uint64_t heap_end;
#define HUGE_SIZE  0x200000ull
#define VMA_PROT_READ  0x1
#define VMA_PROT_WRITE 0x2
#define VMA_PROT_EXEC  0x4
    struct app *out_to;
    int      cr3_borrowed;
    int      vfork_parent;
    volatile int vfork_waiting;
    unsigned long lxcalls;
    unsigned long lxcalls_seen; int stall_ticks, stall_told;
    uint64_t minflt, majflt;
    int      cwd_synth; char cwd_sub[128]; uint32_t cwd_fat;
    char     cwd_path[160];
    uint64_t fork_sig_blocked;
    int      lxabi;
    int      traced;
    uint32_t *gfx;
    int       gfx_w, gfx_h;
    int       rawkb;
    volatile unsigned short rawiq[64];
    volatile int rqh, rqt;
    volatile int ms_x, ms_y, ms_btn;
    volatile int ms_dx, ms_dy;
    volatile int exited;
    volatile int kill;
    int      oom_adj;
    volatile int gdirty;
    char     launch_arg[128];
    uint32_t promises;
    int      pledged;
#define APP_NUNVEIL 8
    struct { char path[48]; uint8_t perms; } uv[APP_NUNVEIL];
    int      nuv;
    volatile int reaping;
#define LX_SYSHIST_N 460
    unsigned int syshist[LX_SYSHIST_N];
    unsigned int syshist_seen[LX_SYSHIST_N];
    int      uv_active;
    int      uv_locked;
    const void *exec_img; uint64_t exec_imgsz;
    const char *const *exec_argv; const char *const *exec_envp;
    struct registers fork_frame;
    int      parent;
    int      pgid;
    int      sid;
    uint64_t rchar, wchar;
    uint64_t rlim_nproc;
    uint64_t rlim_as;
    uint64_t rlim_data;
    uint64_t rlim_nofile;
    uint64_t rlim_cpu;
    uint64_t cpulimit_next;
    uint64_t rlim_fsize;
    uint64_t rlim_memlock;
    uint64_t rlim_core;
    int      pdeathsig;
    int      exit_code;
    int      kill_sig;
    int      zombie;
    volatile int waiting;
    int      ns_id;
#define APP_SSTEP_N 64
    uint64_t sstep_rips[APP_SSTEP_N];
    int      sstep_n;
    int      sstep_remaining;
    uint64_t sc_mask[2];
    int      sc_armed;
    volatile int sc_pending;
    volatile uint64_t sc_nr, sc_a, sc_b, sc_c;
    volatile long sc_retval;
    volatile int sc_run_real;
    void    *sc_sup;
    int      ptraced;
    volatile int trace_stopped;
    volatile int trace_sig;
    void    *trace_sup;
    int      trace_stepping;
    struct bpf_insn seccomp_prog[BPF_MAXINSN];
    int      seccomp_n;
};

extern struct app apps[MAX_APPS];

void descriptors_start(struct app *a, int is_linux);
int  descriptors_fork(struct app *child, struct app *parent);
void descriptors_exec(struct app *a);
void descriptors_end(struct app *a);
int  descriptors_streams(struct app *a);

void mappings_start(struct app *a);
void mappings_choose_address(struct app *a);
int  mappings_add(struct app *a, uint64_t start, uint64_t len, int prot);
int  mappings_add_file(struct app *a, const char *path, uint64_t start, uint64_t len, uint64_t offset, uint64_t filled,
                       int prot);
int  mappings_fork(struct app *child, struct app *parent);
void mappings_begin_exec(struct app *a);
void mappings_finish_exec(struct app *a, int is_started);
void mappings_end(struct app *a);
int  mappings_is_shared(uint64_t at);
int  mappings_place(struct app *a, uint64_t at, char *path, uint64_t *offset);
