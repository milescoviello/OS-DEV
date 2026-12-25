#pragma once
#include <stdint.h>
#include "app.h"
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
    volatile int reaping;
#define LX_SYSHIST_N 460
    unsigned int syshist[LX_SYSHIST_N];
    unsigned int syshist_seen[LX_SYSHIST_N];
    const void *exec_img; uint64_t exec_imgsz;
    const char *const *exec_argv; const char *const *exec_envp;
    struct registers fork_frame;
    int      parent;
    int      pgid;
    int      sid;
    uint64_t rchar, wchar;
    uint64_t cpulimit_next;
    int      pdeathsig;
    int      exit_code;
    int      kill_sig;
    int      zombie;
    volatile int waiting;
    int      ns_id;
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
int  mappings_place(struct app *a, uint64_t at, char *path, uint64_t *offset);

void process_state_start(struct app *a);
int  process_state_fork(struct app *child, struct app *parent);
int  rights_jail(struct app *a, uint32_t promises, const char *path);
uint64_t limits_core(struct app *a);
uint64_t limits_processes(struct app *a);
