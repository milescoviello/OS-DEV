#include "task.h"
#include "syscall.h"
#include "kheap.h"
#include "interrupts.h"
#include "gdt.h"
#include "string.h"
#include "timer.h"
#include "console.h"
#include "vmm.h"
#include "smp.h"

#define STACK_SIZE 16384
#define FXSZ       512
#define STACK_CANARY 0x9e3b8a7c5d6f1024ull

#define MAX_SCHED_CPUS 16
static task_t   *cur[MAX_SCHED_CPUS];
static uint64_t  active_cr3_arr[MAX_SCHED_CPUS];
static uint64_t  g_kernel_cr3;
static inline int mycore(void) { return smp_current_cpu() & (MAX_SCHED_CPUS - 1); }
/* Two loads: the core id, then its slot. A preemption between them would read
 * another core's current task, so interrupts stay off across both. */
static inline task_t *cur_self(void) {
    uint64_t f;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    task_t *t = cur[mycore()];
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
    return t;
}
#define current    (cur_self())
#define CUR_SLOT   (cur[mycore()])

static volatile uint64_t g_stack_min_free = ~0ull;
static char              g_stack_min_who[24];
static volatile uint64_t g_stack_min_total;
unsigned long g_stack_samples;
unsigned long g_stack_offstack;
void task_stack_watch(void) {
    task_t *t = current;
    if (!t || !t->stack_base) return;
    uint64_t rsp;
    __asm__ volatile("mov %%rsp, %0" : "=r"(rsp));
    uint64_t top = t->kstack_top ? t->kstack_top : t->stack_base + STACK_SIZE;
    if (rsp <= t->stack_base || rsp > top) { g_stack_offstack++; return; }
    g_stack_samples++;
    uint64_t freeb = rsp - t->stack_base;
    if (freeb >= g_stack_min_free) return;
    g_stack_min_free = freeb;
    g_stack_min_total = top - t->stack_base;
    const char *n = t->name;
    int i = 0;
    for (; n && n[i] && i < (int)sizeof g_stack_min_who - 1; i++) g_stack_min_who[i] = n[i];
    g_stack_min_who[i] = 0;
}
uint64_t task_stack_low_water(const char **who, uint64_t *total) {
    if (who)   *who   = g_stack_min_who[0] ? g_stack_min_who : "?";
    if (total) *total = g_stack_min_total ? g_stack_min_total : STACK_SIZE;
    return g_stack_min_free == ~0ull ? 0 : g_stack_min_free;
}
#define active_cr3 (active_cr3_arr[mycore()])

static volatile int rq_lock;
static inline void rq_lock_take(void) { while (__atomic_exchange_n(&rq_lock, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause"); }
static inline void rq_lock_give(void) { __atomic_store_n(&rq_lock, 0, __ATOMIC_RELEASE); }

static int     next_id;
static uint64_t g_nr_switches;

static volatile int g_sched_ready;

extern void context_switch(uint64_t *old_rsp, uint64_t new_rsp);
extern void fpu_save(void *area16);
extern void fpu_restore(const void *area16);
extern uint8_t fpu_template[];
extern void     fpu_xsave_to(void *area64);
extern void     fpu_xrstor_from(const void *area64);
extern void     fpu_xsave_template(void *area64);
extern uint32_t fpu_xsave_size(void);
extern uint8_t  fpu_xtemplate[];

/* FXSAVE does not preserve the upper halves of YMM, so AVX needs XSAVE. */
static int      g_use_xsave;
static uint32_t g_fpu_area = FXSZ;
static uint32_t g_fpu_align = 16;

void fpu_xsave_arm(void) {
    extern int fpu_enable_xsave(void);
    if (!fpu_enable_xsave()) {
        static int once; if (!once) { once = 1; kprintf("[ .. ] fpu: no XSAVE/AVX on this CPU -- staying on FXSAVE (AVX binaries will #UD)\n"); }
        return;
    }
    if (!g_use_xsave) {
        uint32_t sz = fpu_xsave_size();
        if (sz < FXSZ) sz = FXSZ;
        g_fpu_area = sz; g_fpu_align = 64; g_use_xsave = 1;
        fpu_xsave_template(fpu_xtemplate);
        { extern uint64_t fpu_xcr0(void);
          kprintf("[ ok ] fpu: XSAVE enabled, XCR0=%lx (state area %u bytes)%s\n",
                  (unsigned long)fpu_xcr0(), sz,
                  (fpu_xcr0() & 0xE0) == 0xE0 ? " -- incl. AVX-512" : ""); }
    }
}

/* XSAVE faults on a misaligned area and kmalloc only guarantees 16 bytes. */
static inline void *fxptr(task_t *t) {
    uintptr_t a = g_fpu_align - 1;
    return (void *)(((uintptr_t)t->fxbuf + a) & ~a);
}
static void fx_alloc(task_t *t) {
    t->fxbuf = kmalloc(g_fpu_area + g_fpu_align);
    if (t->fxbuf)
        memcpy(fxptr(t), g_use_xsave ? fpu_xtemplate : fpu_template, g_fpu_area);
}
static inline void fpu_store(task_t *t) {
    if (g_use_xsave) fpu_xsave_to(fxptr(t)); else fpu_save(fxptr(t));
}
static inline void fpu_load(task_t *t) {
    if (g_use_xsave) fpu_xrstor_from(fxptr(t)); else fpu_restore(fxptr(t));
}

void task_copy_fpu(task_t *dst, task_t *src) {
    if (!dst || !src || !dst->fxbuf || !src->fxbuf) return;
    fpu_store(src);
    memcpy(fxptr(dst), fxptr(src), g_fpu_area);
}

extern uint64_t fpu_xcr0(void);
uint32_t task_fpu_area_size(void) { return g_fpu_area; }
int      task_fpu_is_xsave(void)  { return g_use_xsave; }

const void *task_fpu_snapshot(void) {
    task_t *t = task_self();
    if (!t || !t->fxbuf) return 0;
    fpu_store(t);
    return fxptr(t);
}

/* The image comes from user memory: a reserved MXCSR or header bit would fault in ring 0. */
void task_fpu_install(const void *src, uint32_t len, int fx_only) {
    task_t *t = task_self();
    if (!t || !t->fxbuf) return;
    uint64_t fl;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(fl) :: "memory");
    uint8_t *d = (uint8_t *)fxptr(t);
    const uint8_t *clean = g_use_xsave ? fpu_xtemplate : fpu_template;
    memcpy(d, clean, g_fpu_area);
    if (src) {
        if (len > g_fpu_area) len = g_fpu_area;
        memcpy(d, src, len);
        uint32_t mask = *(const uint32_t *)(clean + 28);
        if (!mask) mask = 0xFFBF;
        *(uint32_t *)(d + 24) &= mask;
        if (g_use_xsave) {
            uint64_t *hdr = (uint64_t *)(d + 512);
            hdr[0] &= fpu_xcr0();
            if (fx_only) hdr[0] &= 3;
            for (int i = 1; i < 8; i++) hdr[i] = 0;
        }
    }
    fpu_load(t);
    __asm__ volatile("push %0; popfq" :: "r"(fl) : "memory", "cc");
}

struct registers *task_uframe(task_t *t) { return t ? t->uframe : 0; }

static task_t *floor_task[MAX_SCHED_CPUS];

#define NICE0_WEIGHT 1024u
static const uint32_t sched_weight[40] = {
    88761, 71755, 56483, 46273, 36291,
    29154, 23254, 18705, 14949, 11916,
     9548,  7620,  6100,  4904,  3906,
     3121,  2501,  1991,  1586,  1277,
     1024,   820,   655,   526,   423,
      335,   272,   215,   172,   137,
      110,    87,    70,    56,    45,
       36,    29,    23,    18,    15 };
static uint32_t nice_to_weight(int nice) {
    if (nice < -20) nice = -20; if (nice > 19) nice = 19;
    return sched_weight[nice + 20];
}
static uint64_t g_min_vruntime;
#define RR_QUANTUM 5
void task_sleep_hint_ns(uint64_t when);

static void sched_place_wake(task_t *t) {
    if (t && t->vruntime < g_min_vruntime) t->vruntime = g_min_vruntime;
}

static inline uint64_t read_cr3(void) {
    uint64_t v; __asm__ volatile("mov %%cr3, %0" : "=r"(v)); return v;
}
static inline void load_cr3(uint64_t v) {
    __asm__ volatile("mov %0, %%cr3" : : "r"(v) : "memory");
}
/* A kernel thread must not run on the last process's page tables: they can be freed under it. */
static inline uint64_t task_want_cr3(const task_t *t) {
    return t->cr3 ? t->cr3 : g_kernel_cr3;
}

uint64_t task_cr3_borrow(uint64_t cr3) {
    uint64_t f;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    task_t *t = cur[mycore()];
    uint64_t prev = t ? t->cr3 : 0;
    if (t) t->cr3 = cr3;
    active_cr3 = cr3;
    load_cr3(cr3);
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
    return prev;
}
void task_cr3_return(uint64_t prev) {
    uint64_t f;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    task_t *t = cur[mycore()];
    if (t) t->cr3 = prev;
    uint64_t want = t ? task_want_cr3(t) : g_kernel_cr3;
    if (want) { active_cr3 = want; load_cr3(want); }
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
}

#define MSR_FS_BASE 0xC0000100u
#define FSBASE_MAXCPUS 16
static uint64_t loaded_fs_base[FSBASE_MAXCPUS];
static int      fs_last_tid[FSBASE_MAXCPUS];
static uint64_t fs_last_seq[FSBASE_MAXCPUS];
static uint64_t fs_seq;
static void load_fs_base(uint64_t b) {
    __asm__ volatile("wrmsr" : : "c"(MSR_FS_BASE), "a"((uint32_t)b), "d"((uint32_t)(b >> 32)));
    int c = mycore();
    loaded_fs_base[c] = b;
    fs_last_tid[c] = current ? current->id : -1;
    fs_last_seq[c] = __atomic_add_fetch(&fs_seq, 1, __ATOMIC_RELAXED);
    if (current) { current->fs_stamp = fs_last_seq[c]; current->fs_core = c; }
}
void task_fs_base_last(int *tid, uint64_t *seq, uint64_t *now) {
    int c = mycore();
    if (tid) *tid = fs_last_tid[c];
    if (seq) *seq = fs_last_seq[c];
    if (now) *now = __atomic_load_n(&fs_seq, __ATOMIC_RELAXED);
}
void task_fs_base_stamp(uint64_t *seq, int *core) {
    if (seq)  *seq  = current ? current->fs_stamp : 0;
    if (core) *core = current ? current->fs_core : -1;
}
void task_set_fs_base(uint64_t b) { current->fs_base = b; load_fs_base(b); }

uint64_t task_fs_base(void) { return current ? current->fs_base : 0; }
void task_set_name(const char *n) {
    task_t *t = current; if (!t || !n) return;
    int i = 0; for (; i < (int)sizeof t->name - 1 && n[i]; i++) t->name[i] = n[i];
    t->name[i] = 0;
}
const char *task_name_of(task_t *t) { return t ? t->name : ""; }

uint64_t task_fs_base_live_value(void) {
    uint32_t lo = 0, hi = 0;
    __asm__ volatile("rdmsr" : "=a"(lo), "=d"(hi) : "c"(MSR_FS_BASE));
    return ((uint64_t)hi << 32) | lo;
}
void task_fs_base_live(uint64_t *live, uint64_t *cached, int *core) {
    uint32_t lo = 0, hi = 0;
    __asm__ volatile("rdmsr" : "=a"(lo), "=d"(hi) : "c"(MSR_FS_BASE));
    if (live) *live = ((uint64_t)hi << 32) | lo;
    if (core) *core = mycore();
    if (cached) *cached = loaded_fs_base[mycore()];
}

uint64_t task_nswitch_of(task_t *t) { return t ? t->nswitch : 0; }

void task_kernel_enter(void) { if (current) current->in_kernel++; }
void task_kernel_leave(void) {
    task_t *t = current;
    if (!t) return;
    if (t->in_kernel > 0) t->in_kernel--;
    if (t->in_kernel == 0 && t->stop_pending) {
        t->stop_pending = 0;
        task_exit();
    }
}
int task_stop_pending(void) { return current ? current->stop_pending : 0; }

void task_copy_tls(task_t *dst, task_t *src) {
    if (!dst || !src) return;
    dst->fs_base = src->fs_base;
    dst->robust  = src->robust;
}

void task_set_robust(uint64_t r) { current->robust = r; }
uint64_t task_robust(void) { return current->robust; }

static inline uint64_t irq_save(void) {
    uint64_t f;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    return f;
}
static inline void irq_restore(uint64_t f) {
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
}

static task_t *core_prev[MAX_SCHED_CPUS];
/* A task stays unpickable and unfreeable until the next task on its core has left its stack. */
static task_t *core_dying[MAX_SCHED_CPUS];
static task_t *core_leaving[MAX_SCHED_CPUS];
void task_finish_switch(void) {
    int c = mycore();
    task_t *d = core_dying[c];
    if (d) { core_dying[c] = 0; __atomic_store_n(&d->off_cpu, 1, __ATOMIC_RELEASE); }
    core_leaving[c] = 0;
    task_t *p = core_prev[c];
    if (!p) return;
    core_prev[c] = 0;
    uint64_t f = irq_save();
    rq_lock_take();
    if (p->state == TASK_RUNNING) {
        p->state = TASK_READY;
        p->ready_since = timer_ms();
    }
    p->nivcsw++;
    rq_lock_give();
    irq_restore(f);
}

static void thread_trampoline(void) {
    task_finish_switch();
    void (*entry)(void) = current->entry;
    interrupts_enable();
    entry();
    task_exit();
}

uint64_t g_idle_cycles;
static inline uint64_t idle_tsc(void) {
    uint32_t lo, hi; __asm__ volatile("rdtsc" : "=a"(lo), "=d"(hi));
    return ((uint64_t)hi << 32) | lo;
}
/* sti takes effect after the next instruction, so no wakeup is lost between sti and hlt. */
static void idle_loop(void) {
    for (;;) {
        uint64_t t0 = idle_tsc();
        int me = smp_current_cpu() & 15;
        smp_core_idle[me] = 1;
        __asm__ volatile("sti; hlt");
        smp_core_idle[me] = 0;
        smp_resched_ack(me);
        g_idle_cycles += idle_tsc() - t0;
    }
}

void sched_init(void) {
    task_t *t = kzalloc(sizeof(task_t));
    t->id = __atomic_fetch_add(&next_id, 1, __ATOMIC_RELAXED);
    t->state = TASK_RUNNING;
    t->next = t;
    t->weight = NICE0_WEIGHT;
    t->cr3 = read_cr3();
    active_cr3 = t->cr3;
    g_kernel_cr3 = t->cr3;
    fx_alloc(t);
    t->last_in = timer_ms();
    t->pin_core = mycore();
    t->affinity = ~0u;
    CUR_SLOT = t;
    task_t *idle = task_create(idle_loop, read_cr3(), 0);
    idle->pin_core = mycore();
    idle->is_floor = 1;
    floor_task[mycore()] = idle;
    __atomic_store_n(&g_sched_ready, 1, __ATOMIC_RELEASE);
}

void task_register_ap_core(void) {
    while (!__atomic_load_n(&g_sched_ready, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    int c = mycore();
    task_t *self = kzalloc(sizeof(task_t));
    self->id = __atomic_fetch_add(&next_id, 1, __ATOMIC_RELAXED);
    self->state = TASK_RUNNING;
    self->weight = NICE0_WEIGHT;
    self->vruntime = g_min_vruntime;
    self->cr3 = read_cr3();
    self->pin_core = c;
    self->affinity = ~0u;
    fx_alloc(self);
    self->last_in = timer_ms();

    task_t *idle = kzalloc(sizeof(task_t));
    idle->id = __atomic_fetch_add(&next_id, 1, __ATOMIC_RELAXED);
    idle->state = TASK_READY;
    idle->entry = idle_loop;
    idle->weight = NICE0_WEIGHT;
    idle->vruntime = g_min_vruntime;
    idle->cr3 = read_cr3();
    idle->pin_core = c;
    idle->affinity = ~0u;
    idle->is_floor = 1;
    fx_alloc(idle);
    uint8_t *stack = kstack_alloc(STACK_SIZE);
    idle->stack_base = (uint64_t)stack;
    if (stack) {
        *(volatile uint64_t *)stack = STACK_CANARY;
        uint64_t top = ((uint64_t)stack + STACK_SIZE) & ~15ull;
        idle->kstack_top = top;
        uint64_t *sp = (uint64_t *)top;
        *--sp = (uint64_t)thread_trampoline;
        *--sp = 0; *--sp = 0; *--sp = 0; *--sp = 0; *--sp = 0; *--sp = 0;
        idle->rsp = (uint64_t)sp;
    }

    rq_lock_take();
    self->next = cur[0]->next;
    cur[0]->next = self;
    idle->next = self->next;
    self->next = idle;
    rq_lock_give();

    cur[c] = self;
    active_cr3_arr[c] = self->cr3;
    floor_task[c] = idle;
}

task_t *task_create(void (*entry)(void), uint64_t cr3, void *proc) {
    return task_create_stack(entry, cr3, proc, STACK_SIZE);
}

static task_t *task_create_stack_as(void (*entry)(void), uint64_t cr3, void *proc, int stack_size,
                                    int state);
task_t *task_create_stack_suspended(void (*entry)(void), uint64_t cr3, void *proc, int stack_size) {
    return task_create_stack_as(entry, cr3, proc, stack_size, TASK_STOPPED);
}

task_t *task_create_stack(void (*entry)(void), uint64_t cr3, void *proc, int stack_size) {
    return task_create_stack_as(entry, cr3, proc, stack_size, TASK_READY);
}

static task_t *task_create_stack_as(void (*entry)(void), uint64_t cr3, void *proc, int stack_size,
                                    int state) {
    task_t *t = kzalloc(sizeof(task_t));
    if (!t) return 0;
    t->id = __atomic_fetch_add(&next_id, 1, __ATOMIC_RELAXED);
    t->entry = entry;
    t->state = state;
    t->weight = NICE0_WEIGHT;
    t->vruntime = g_min_vruntime;
    t->cr3 = cr3;
    t->proc = proc;

    fx_alloc(t);

    uint8_t *stack = kstack_alloc(stack_size);
    if (!stack || !t->fxbuf) {
        if (stack) kstack_free(stack, stack_size);
        if (t->fxbuf) kfree(t->fxbuf);
        kfree(t);
        return 0;
    }
    t->stack_base = (uint64_t)stack;
    *(volatile uint64_t *)stack = STACK_CANARY;

    uint64_t top = ((uint64_t)stack + stack_size) & ~15ull;
    t->kstack_top = top;
    uint64_t *sp = (uint64_t *)top;
    *--sp = (uint64_t)thread_trampoline;
    *--sp = 0;
    *--sp = 0;
    *--sp = 0;
    *--sp = 0;
    *--sp = 0;
    *--sp = 0;
    t->rsp = (uint64_t)sp;

    t->pin_core = -1;
    t->affinity = ~0u;

    uint64_t f = irq_save();
    rq_lock_take();
    t->next = current->next;
    current->next = t;
    rq_lock_give();
    irq_restore(f);
    return t;
}

/* Another core's floor task runs on that core's own stack and must never be picked here. */
static inline int sched_eligible(task_t *t) {
    if (t->is_floor) return 0;
    if (t->pin_core >= 0) return t->pin_core == mycore();
    return (t->affinity >> mycore()) & 1;
}

static void switch_to_next(void) {
    rq_lock_take();
    task_t *prev = current;
    if (prev->stack_base && *(volatile uint64_t *)prev->stack_base != STACK_CANARY) {
        interrupts_disable();
        kprintf("\n*** KERNEL STACK OVERFLOW (task %lu): canary at %p clobbered ***\n"
                "    a deep call chain overran the task's kernel stack; system halted.\n",
                (unsigned long)prev->id, (void *)prev->stack_base);
        for (;;) __asm__ volatile("cli; hlt");
    }
    uint64_t now = timer_ms();

    uint64_t slice = now - prev->last_in;
    prev->last_in = now;
    prev->run_ms += slice;
    if (!prev->is_floor) {
        uint64_t charge = slice * NICE0_WEIGHT / (prev->weight ? prev->weight : NICE0_WEIGHT);
        if (charge == 0) charge = 1;
        prev->vruntime += charge;
    }
    if (prev->policy == SCHED_RR && prev->rt_ticks > 0) prev->rt_ticks--;

    task_t *best = 0;
    int top_rt = -1;
    for (task_t *u = prev->next; ; u = u->next) {
        if (sched_eligible(u) && ((u == prev && u->state == TASK_RUNNING) || u->state == TASK_READY)
            && u->policy != SCHED_OTHER && u->rt_priority > top_rt)
            top_rt = u->rt_priority;
        if (u == prev) break;
    }
    if (top_rt >= 0) {
        int prev_top = (sched_eligible(prev) && (prev->state == TASK_RUNNING || prev->state == TASK_READY)
                        && prev->policy != SCHED_OTHER && prev->rt_priority == top_rt);
        if (prev_top && !(prev->policy == SCHED_RR && prev->rt_ticks <= 0)) {
            best = prev;
        } else {
            for (task_t *u = prev->next; ; u = u->next) {
                if (sched_eligible(u) && ((u == prev && u->state == TASK_RUNNING) || u->state == TASK_READY)
                    && u->policy != SCHED_OTHER && u->rt_priority == top_rt) { best = u; break; }
                if (u == prev) break;
            }
            if (!best) best = prev;
            if (prev_top) prev->rt_ticks = RR_QUANTUM;
            if (best && best != prev && best->policy == SCHED_RR) best->rt_ticks = RR_QUANTUM;
        }
    } else {
        task_t *t = prev;
        do {
            if (sched_eligible(t) && ((t == prev && t->state == TASK_RUNNING) || t->state == TASK_READY))
                if (!best || t->vruntime < best->vruntime) best = t;
            t = t->next;
        } while (t != prev);
        if (best) g_min_vruntime = best->vruntime;
    }

    task_t *next;
    if (best == prev) { rq_lock_give(); return; }
    if (best) { next = best; }
    else {
        if (prev->state == TASK_RUNNING || prev->state == TASK_READY)
            { rq_lock_give(); return; }
        task_t *floor = floor_task[mycore()];
        if (!floor || prev == floor)
            { rq_lock_give(); return; }
        next = floor;
    }

    int prev_was_running = (prev->state == TASK_RUNNING);
    if (!prev_was_running) prev->nvcsw++;
    core_prev[mycore()] = prev_was_running ? prev : 0;
    core_leaving[mycore()] = prev;

    next->state = TASK_RUNNING;
    if (next->ready_since) {
        next->rq_wait_ms += now - next->ready_since;
        next->ready_since = 0;
    }
    CUR_SLOT = next;
    g_nr_switches++;

    next->last_in = now;
    next->nswitch++;

    rq_lock_give();

    {   uint64_t want = task_want_cr3(next);
        if (want && want != active_cr3) { active_cr3 = want; load_cr3(want); }
    }
    if (next->kstack_top)
        tss_set_rsp0(next->kstack_top);
    if (prev->fxbuf) fpu_store(prev);
    if (next->fxbuf) fpu_load(next);
    load_fs_base(next->fs_base);
    context_switch(&prev->rsp, next->rsp);
    task_finish_switch();
}

void schedule(void) {
    uint64_t f = irq_save();
    switch_to_next();
    irq_restore(f);
}

void sched_tick(void) {
    if (current)
        switch_to_next();
}

void task_yield(void) {
    uint64_t f = irq_save();
    switch_to_next();
    irq_restore(f);
}

void task_block(void) {
    uint64_t f = irq_save();
    rq_lock_take();
    if (current && current->stop_pending) {
        current->stop_pending = 0;
        rq_lock_give();
        irq_restore(f);
        task_exit();
    }
    if (current->wake_pending) {
        current->wake_pending = 0;
        rq_lock_give();
        irq_restore(f);
        return;
    }
    current->wchan = (uint64_t)__builtin_return_address(0);
    current->wake_at = 0;
    current->state = TASK_BLOCKED;
    rq_lock_give();
    switch_to_next();
    irq_restore(f);
}

void task_block_timeout(uint64_t deadline_ms) {
    uint64_t f = irq_save();
    rq_lock_take();
    if (current && current->stop_pending) {
        current->stop_pending = 0;
        rq_lock_give();
        irq_restore(f);
        task_exit();
    }
    if (current->wake_pending) {
        current->wake_pending = 0;
        rq_lock_give();
        irq_restore(f);
        return;
    }
    current->wchan = (uint64_t)__builtin_return_address(0);
    current->wake_at = deadline_ms * 1000000ull;
    task_sleep_hint_ns(current->wake_at);
    current->state = TASK_BLOCKED;
    rq_lock_give();
    switch_to_next();
    irq_restore(f);
}

/* `state` is not enough: a task that has set BLOCKED still runs on its stack until the switch. */
static int task_on_a_cpu(task_t *t) {
    for (int c = 0; c < MAX_SCHED_CPUS; c++)
        if (cur[c] == t || core_leaving[c] == t || core_prev[c] == t || core_dying[c] == t) return 1;
    return 0;
}

int task_is_on_cpu(task_t *t) {
    uint64_t f = irq_save();
    rq_lock_take();
    int on = t ? task_on_a_cpu(t) : 0;
    rq_lock_give();
    irq_restore(f);
    return on;
}

/* A wake that lands before the task has blocked is remembered, and the next block consumes it. */
void task_wake(task_t *t) {
    uint64_t f = irq_save();
    rq_lock_take();
    if (t && t->state == TASK_BLOCKED && !task_on_a_cpu(t)) {
        t->wake_at = 0;
        t->state = TASK_READY;
        t->ready_since = timer_ms();
        t->wake_pending = 0;
        sched_place_wake(t);
    } else if (t && t->state == TASK_BLOCKED) {
        t->wake_pending = 1;
        t->wake_at = timer_ns();
        if (!t->wake_at) t->wake_at = 1;
        task_sleep_hint_ns(t->wake_at);
    } else if (t) {
        t->wake_pending = 1;
    }
    rq_lock_give();
    irq_restore(f);
    if (!smp_send_resched_ipi() && t && t->state == TASK_READY) {
        static volatile uint64_t last_poke_tsc;
        uint64_t nowt = idle_tsc();
        uint64_t cpm  = timer_cycles_per_ms();
        uint64_t gap  = cpm ? (cpm / 5) : 0;
        if (gap && nowt - __atomic_load_n(&last_poke_tsc, __ATOMIC_RELAXED) >= gap) {
            int worst = -1; uint64_t worst_vr = 0;
            for (int c = 0; c < MAX_SCHED_CPUS; c++) {
                task_t *r = cur[c];
                if (!r || r == t) continue;
                if (worst < 0 || r->vruntime > worst_vr) { worst = c; worst_vr = r->vruntime; }
            }
            if (worst >= 0 && t->vruntime < worst_vr) {
                __atomic_store_n(&last_poke_tsc, nowt, __ATOMIC_RELAXED);
                smp_send_resched_cpu(worst);
            }
        }
    }
}

void task_sleep_ms(uint64_t ms) {
    if (!current || current->pin_core >= 0) {
        uint64_t target = timer_ms() + ms;
        while (timer_ms() < target) {
            uint64_t t0 = idle_tsc();
            __asm__ volatile("sti; hlt");
            g_idle_cycles += idle_tsc() - t0;
        }
        return;
    }
    uint64_t f = irq_save();
    rq_lock_take();
    if (current->stop_pending) {
        current->stop_pending = 0;
        rq_lock_give();
        irq_restore(f);
        task_exit();
    }
    current->wchan = (uint64_t)__builtin_return_address(0);
    current->wake_at = timer_ns() + ms * 1000000ull;
    task_sleep_hint_ns(current->wake_at);
    current->state = TASK_BLOCKED;
    rq_lock_give();
    switch_to_next();
    irq_restore(f);
}

static volatile uint64_t g_next_wake_ns;

void task_sleep_hint_ns(uint64_t when) {
    uint64_t cur_hint = __atomic_load_n(&g_next_wake_ns, __ATOMIC_RELAXED);
    while (!cur_hint || when < cur_hint)
        if (__atomic_compare_exchange_n(&g_next_wake_ns, &cur_hint, when, 0,
                                        __ATOMIC_RELAXED, __ATOMIC_RELAXED)) break;
}

void task_wake_sleepers(void) {
    if (!current) return;
    {
        uint64_t hint = __atomic_load_n(&g_next_wake_ns, __ATOMIC_RELAXED);
        if (hint && timer_ns() < hint) return;
    }
    rq_lock_take();
    uint64_t now = timer_ns();
    uint64_t soonest = 0;
    task_t *t = current;
    do {
        if (t->state == TASK_BLOCKED && t->wake_at && t->wake_at <= now && !task_on_a_cpu(t)) {
            t->wake_at = 0;
            t->state = TASK_READY;
            t->ready_since = now;
            sched_place_wake(t);
        }
        if (t->state == TASK_BLOCKED && t->wake_at &&
            (!soonest || t->wake_at < soonest)) soonest = t->wake_at;
        t = t->next;
    } while (t != current);
    __atomic_store_n(&g_next_wake_ns, soonest, __ATOMIC_RELAXED);
    rq_lock_give();
}

#define LOAD_FSHIFT  11
#define LOAD_FIXED_1 (1u << LOAD_FSHIFT)
#define LOAD_EXP_1   1884
#define LOAD_EXP_5   2014
#define LOAD_EXP_15  2037
static uint64_t load_avg[3];
static uint64_t load_next_ms;

int task_runnable_count(void) {
    task_t *me = current;
    if (!me) return 0;
    uint64_t f = irq_save();
    rq_lock_take();
    int n = 0; task_t *t = me;
    do {
        if (!t->is_floor && (t->state == TASK_RUNNING || t->state == TASK_READY)) n++;
        t = t->next;
    } while (t != me);
    rq_lock_give();
    irq_restore(f);
    return n;
}

void loadavg_sample(void) {
    uint64_t now = timer_ms();
    if (now < load_next_ms) return;
    load_next_ms = now + 5000;
    uint64_t active = (uint64_t)task_runnable_count() << LOAD_FSHIFT;
    static const uint64_t exp_[3] = { LOAD_EXP_1, LOAD_EXP_5, LOAD_EXP_15 };
    for (int i = 0; i < 3; i++)
        load_avg[i] = (load_avg[i] * exp_[i] + active * (LOAD_FIXED_1 - exp_[i])) >> LOAD_FSHIFT;
}

void task_loadavg(uint64_t out[3]) {
    out[0] = load_avg[0]; out[1] = load_avg[1]; out[2] = load_avg[2];
}

static volatile int g_in_hlt;
static volatile uint64_t g_hlt_idle_ms;

static uint64_t core_user_ms[MAX_SCHED_CPUS], core_sys_ms[MAX_SCHED_CPUS];

void task_cpu_tick(uint64_t ms, int user) {
    if (mycore() == 0 && g_in_hlt) { g_hlt_idle_ms += ms; return; }
    if (!current) return;
    if (user) { current->utime_ms += ms; core_user_ms[mycore()] += ms; }
    else      { current->stime_ms += ms; core_sys_ms[mycore()]  += ms; }
}

int task_set_nice(int nice) {
    if (!current) return 0;
    if (nice < -20) nice = -20; if (nice > 19) nice = 19;
    current->nice = nice;
    current->weight = nice_to_weight(nice);
    return nice;
}
int task_get_nice(void) { return current ? current->nice : 0; }

int task_set_sched(int policy, int rt_priority) {
    if (!current) return -1;
    if (policy != SCHED_OTHER && policy != SCHED_FIFO && policy != SCHED_RR) return -1;
    if (policy == SCHED_OTHER) {
        current->policy = SCHED_OTHER;
        current->rt_priority = 0;
        if (current->vruntime < g_min_vruntime) current->vruntime = g_min_vruntime;
    } else {
        if (rt_priority < 1) rt_priority = 1; if (rt_priority > 99) rt_priority = 99;
        current->policy = policy;
        current->rt_priority = rt_priority;
        current->rt_ticks = RR_QUANTUM;
    }
    return 0;
}
int task_sched_get_priority_max(int policy) {
    if (policy == SCHED_FIFO || policy == SCHED_RR) return 99;
    if (policy == SCHED_OTHER) return 0;
    return -1;
}
int task_sched_get_priority_min(int policy) {
    if (policy == SCHED_FIFO || policy == SCHED_RR) return 1;
    if (policy == SCHED_OTHER) return 0;
    return -1;
}
int task_get_sched(void) { return current ? current->policy : -1; }
int task_get_sched_priority(void) { return current ? current->rt_priority : -1; }
void task_sched_rr_get_interval(long *sec, long *nsec) {
    uint64_t ms = (uint64_t)RR_QUANTUM * timer_tick_ms();
    *sec = (long)(ms / 1000);
    *nsec = (long)((ms % 1000) * 1000000);
}

static inline uint32_t online_mask(void) {
    int nc = smp_cpu_count;
    if (nc < 1) nc = 1;
    if (nc > MAX_SCHED_CPUS) nc = MAX_SCHED_CPUS;
    return (uint32_t)((1u << nc) - 1);
}

int task_set_affinity(uint32_t mask) {
    if (!current) return -1;
    mask &= online_mask();
    if (!mask) return -1;
    current->affinity = mask;
    if (!((mask >> mycore()) & 1)) task_yield();
    return 0;
}
uint32_t task_get_affinity(void) {
    if (!current) return 0;
    return current->affinity & online_mask();
}

/* A task stopped inside the kernel would keep its locks forever, so the stop waits for the syscall exit. */
void task_stop(task_t *t) {
    uint64_t f = irq_save();
    rq_lock_take();
    if (t && t != current && t->in_kernel > 0 &&
        t->state != TASK_BLOCKED &&
        t->state != TASK_DEAD && t->state != TASK_STOPPED) {
        t->stop_pending = 1;
        t->wake_at = 0;
        rq_lock_give();
        irq_restore(f);
        task_wake(t);
        return;
    }
    if (t && t != current && t->state != TASK_DEAD && t->state != TASK_STOPPED) {
        t->state = TASK_STOPPED;
        t->wake_at = 0;
        t->wake_pending = 0;
    }
    rq_lock_give();
    irq_restore(f);
}

int task_off_stack(task_t *t) {
    if (!t) return 1;
    if (__atomic_load_n(&t->off_cpu, __ATOMIC_ACQUIRE)) return 1;
    uint64_t f = irq_save();
    rq_lock_take();
    int on = 0;
    for (int c = 0; c < MAX_SCHED_CPUS; c++)
        if (cur[c] == t || core_leaving[c] == t || core_prev[c] == t || core_dying[c] == t) { on = 1; break; }
    rq_lock_give();
    irq_restore(f);
    return !on;
}

/* task_free leaves the ring alone, so a task that is still linked must be unlinked first. */
int task_retire_stopped(task_t *t) {
    if (!t) return 0;
    uint64_t f = irq_save();
    rq_lock_take();
    int ok = 0;
    int on = 0;
    for (int c = 0; c < MAX_SCHED_CPUS; c++)
        if (cur[c] == t || core_leaving[c] == t || core_prev[c] == t || core_dying[c] == t) { on = 1; break; }
    if (!on && t->state == TASK_STOPPED && t->next && t->next != t) {
        task_t *prev = t->next;
        while (prev->next != t && prev->next) prev = prev->next;
        if (prev->next == t) {
            prev->next = t->next;
            t->next = 0;
            t->state = TASK_DEAD;
            ok = 1;
        }
    }
    rq_lock_give();
    irq_restore(f);
    return ok;
}

void task_report_why_idle(task_t *t) {
    if (!t) { kprintf("[sched]   (no task)\n"); return; }
    uint64_t f = irq_save();
    rq_lock_take();
    int in_ring = 0, hops = 0;
    for (task_t *u = t->next; u && hops < 4096; u = u->next, hops++) {
        if (u == t) { in_ring = 1; break; }
    }
    int on_cpu = 0;
    for (int c = 0; c < MAX_SCHED_CPUS; c++) if (cur[c] == t) { on_cpu = 1; break; }
    unsigned om = online_mask();
    rq_lock_give();
    irq_restore(f);
    kprintf("[sched]   tid %d state=%d in_ring=%d ring_hops=%d on_cpu=%d "
            "affinity=%x online=%x eligible_anywhere=%d pin=%d wake_pending=%d off_cpu=%d\n",
            t->id, (int)t->state, in_ring, hops, on_cpu,
            (unsigned)t->affinity, om, (t->affinity & om) != 0, t->pin_core,
            t->wake_pending, (int)__atomic_load_n(&t->off_cpu, __ATOMIC_ACQUIRE));
}

void task_cont(task_t *t) {
    uint64_t f = irq_save();
    rq_lock_take();
    if (t && t->state == TASK_STOPPED && !task_on_a_cpu(t)) {
        t->state = TASK_READY;
        sched_place_wake(t);
    } else if (t && t->state == TASK_STOPPED) {
        t->state = TASK_BLOCKED;
        t->wake_at = timer_ns();
        if (!t->wake_at) t->wake_at = 1;
        task_sleep_hint_ns(t->wake_at);
    }
    rq_lock_give();
    irq_restore(f);
}

void task_exit(void) {
    irq_save();
    rq_lock_take();
    task_t *dead = current;
    dead->state = TASK_DEAD;

    task_t *prev = dead->next;
    while (prev->next != dead)
        prev = prev->next;
    prev->next = dead->next;

    task_t *next = 0;
    task_t *t = dead->next;
    do {
        if (sched_eligible(t) && t->state == TASK_READY)
            if (!next || t->vruntime < next->vruntime) next = t;
        t = t->next;
    } while (t != dead->next);
    if (!next) next = floor_task[mycore()];

    next->state = TASK_RUNNING;
    CUR_SLOT = next;
    next->last_in = timer_ms();
    next->nswitch++;
    rq_lock_give();

    {   uint64_t want = task_want_cr3(next);
        if (want && want != active_cr3) { active_cr3 = want; load_cr3(want); }
    }
    if (next->kstack_top)
        tss_set_rsp0(next->kstack_top);
    if (next->fxbuf) fpu_load(next);
    load_fs_base(next->fs_base);
    core_dying[mycore()] = dead;
    context_switch(&dead->rsp, next->rsp);
}

void task_free(task_t *t) {
    if (!t) return;
    if (t->stack_base) kstack_free((void *)t->stack_base, t->kstack_top - t->stack_base);
    if (t->fxbuf) kfree(t->fxbuf);
    if (t->sig_saved) kfree(t->sig_saved);
    kfree(t);
}

int task_current_id(void) {
    return current ? current->id : 0;
}

task_t *task_self(void) {
    return current;
}

int task_pin_here(void) {
    uint64_t f = irq_save();
    rq_lock_take();
    int saved = current->pin_core;
    current->pin_core = mycore();
    rq_lock_give();
    irq_restore(f);
    return saved;
}
void task_unpin(int saved_pin_core) {
    uint64_t f = irq_save();
    rq_lock_take();
    current->pin_core = saved_pin_core;
    rq_lock_give();
    irq_restore(f);
}

uint64_t task_vruntime_self(void) { return current ? current->vruntime : 0; }

void sched_selftest(void) {
    uint64_t a = task_vruntime_self();
    for (int i = 0; i < 64; i++) task_yield();
    uint64_t b = task_vruntime_self();
    uint64_t d = b - a;
    if (d >= 64)
        kprintf("[ ok ] sched: 64 sub-millisecond yields advanced vruntime by %lu "
                "(>=64: a yield-spinner cannot starve a lock holder)\n", (unsigned long)d);
    else
        kprintf("[FAIL] sched: 64 fast yields advanced vruntime by only %lu (need >=64) "
                "— yield-spinners accrue nothing and WILL starve other runnable tasks\n",
                (unsigned long)d);
}

int task_count(void) {
    task_t *me = current;
    if (!me) return 0;
    uint64_t f = irq_save();
    rq_lock_take();
    int n = 0;
    task_t *t = me;
    do { if (t->state != TASK_DEAD) n++; t = t->next; } while (t != me);
    rq_lock_give();
    irq_restore(f);
    return n;
}

int task_snapshot(task_info_t *out, int max) {
    uint64_t f = irq_save();
    rq_lock_take();
    int n = 0;
    if (current) {
        task_t *t = current;
        uint64_t now = timer_ms();
        do {
            if (n >= max) break;
            out[n].id = t->id; out[n].state = (int)t->state; out[n].proc = t->proc;
            uint64_t rm = t->run_ms;
            if (t->state == TASK_RUNNING) rm += now - t->last_in;
            out[n].run_ms = rm; out[n].nswitch = t->nswitch; out[n].rq_wait_ms = t->rq_wait_ms;
            out[n].wchan = (t->state == TASK_BLOCKED) ? t->wchan : 0;
            out[n].nice = t->nice;
            out[n].policy = t->policy; out[n].rt_priority = t->rt_priority;
            n++; t = t->next;
        } while (t != current);
    }
    rq_lock_give();
    irq_restore(f);
    return n;
}

uint64_t task_idle_ms(void) {
    uint64_t rm = 0;
    uint64_t now = timer_ms();
    for (int i = 0; i < MAX_SCHED_CPUS; i++) {
        task_t *ft = floor_task[i];
        if (!ft) continue;
        rm += ft->run_ms;
        if (ft->state == TASK_RUNNING) rm += now - ft->last_in;
    }
    return rm;
}

void idle_hlt(void) {
    g_in_hlt = 1;
    __asm__ volatile("sti; hlt");
    g_in_hlt = 0;
}
uint64_t task_idle_hlt_ms(void) { return g_hlt_idle_ms; }

uint64_t task_ctxt_count(void)    { return g_nr_switches; }
uint64_t task_total_spawned(void) { return (uint64_t)next_id; }

void task_percore_times(int core, uint64_t *user_ms, uint64_t *sys_ms, uint64_t *idle_ms) {
    if (core < 0 || core >= MAX_SCHED_CPUS) { if (user_ms) *user_ms = 0; if (sys_ms) *sys_ms = 0; if (idle_ms) *idle_ms = 0; return; }
    if (user_ms) *user_ms = core_user_ms[core];
    if (sys_ms)  *sys_ms  = core_sys_ms[core];
    if (idle_ms) {
        uint64_t rm = 0;
        task_t *ft = floor_task[core];
        if (ft) {
            rm = ft->run_ms;
            if (ft->state == TASK_RUNNING) rm += timer_ms() - ft->last_in;
        }
        if (core == 0) rm += g_hlt_idle_ms;
        *idle_ms = rm;
    }
}

int task_blocked_count(void) {
    int b = 0;
    task_t *me = current;
    if (me) {
        uint64_t f = irq_save();
        rq_lock_take();
        task_t *t = me;
        do { if (!t->is_floor && t->state == TASK_BLOCKED) b++;
             t = t->next; } while (t != me);
        rq_lock_give();
        irq_restore(f);
    }
    return b;
}
