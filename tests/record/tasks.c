// fixed: task.c s/if (best) g_min_vruntime = best->vruntime;/if (best \&\& best->vruntime > g_min_vruntime) g_min_vruntime = best->vruntime;/
// fixed: task.c s/prev->vruntime += charge;/& if (prev->vruntime + 50 < g_min_vruntime) prev->vruntime = g_min_vruntime - 50;/
#include "record.h"
#undef FD_SETSIZE
#undef FD_SET
#undef FD_CLR
#undef FD_ISSET
#undef FD_ZERO
#define fd_set kernel_fd_set
#define timeval kernel_timeval
#define __asm__ if (0) __asm__
#include "task.c"
#undef __asm__

enum { CPUS = 3, MOST = 40 };

int smp_cpu_count = CPUS;
volatile unsigned char smp_core_idle[16];
uint8_t fpu_template[512], fpu_xtemplate[4096];
static int cpu;
static uint64_t ticks = 1;

int smp_current_cpu(void) { return cpu; }
int smp_send_resched_ipi(void) { return 0; }
int smp_send_resched_cpu(int to) { (void)to; return 0; }
void smp_resched_ack(int to) { (void)to; }
uint64_t timer_ms(void) { return ticks * 10; }
uint64_t timer_ns(void) { return ticks * 10000000; }
uint64_t timer_cycles_per_ms(void) { return 0; }
uint32_t timer_tick_ms(void) { return 10; }
void *kmalloc(size_t size) { return malloc(size); }
void *kzalloc(size_t size) { return calloc(1, size); }
void kfree(void *block) { free(block); }
void *kstack_alloc(uint64_t size) { return aligned_alloc(4096, size); }
void kstack_free(void *start, uint64_t size) { (void)size; free(start); }
void kprintf(const char *format, ...) { (void)format; }
void interrupts_enable(void) {}
void interrupts_disable(void) {}
void tss_set_rsp0(uint64_t stack) { (void)stack; }
void context_switch(uint64_t *saved, uint64_t next) { (void)saved; (void)next; }
void fpu_save(void *area) { (void)area; }
void fpu_restore(const void *area) { (void)area; }
void fpu_xsave_to(void *area) { (void)area; }
void fpu_xrstor_from(const void *area) { (void)area; }
void fpu_xsave_template(void *area) { (void)area; }
int fpu_enable_xsave(void) { return 0; }
uint32_t fpu_xsave_size(void) { return 512; }
uint64_t fpu_xcr0(void) { return 0; }

static void entry(void) {}
static task_t *tasks[MOST];
static int count;

static int is_free(task_t *task) { return task->pin_core < 0; }

static void step(void) {
    ticks += rng_below(3) == 0 ? rng_below(4) : 0;
    cpu = rng_below(CPUS);
    uint32_t kind = rng_below(24);
    task_t *running = task_self();
    task_t *other = count ? tasks[rng_below(count)] : 0;
    int number = rng_below(100);
    if (kind < 6) task_yield();
    else if (kind < 9 && count < MOST) tasks[count++] = number % 4 ? task_create(entry, 0, 0) : task_create_stack_suspended(entry, 0, 0, 16384);
    else if (kind == 9 && is_free(running)) task_block();
    else if (kind == 10 && is_free(running)) task_block_timeout(timer_ms() + number);
    else if (kind == 11 && is_free(running)) task_sleep_ms(number);
    else if (kind < 15) task_wake(other);
    else if (kind == 15) task_set_nice(number - 50);
    else if (kind == 16) task_set_sched(number % 4, number);
    else if (kind == 17 && other) task_stop(other);
    else if (kind < 20 && other) task_cont(other);
    else if (kind == 20 && is_free(running)) task_set_affinity(number % 9);
    else if (kind == 21) task_wake_sleepers();
    else if (kind == 22) task_cpu_tick(10, number % 2);
    else if (kind == 23 && is_free(running) && number < 30) {
        task_exit();
        task_finish_switch();
        for (int i = 0; i < count; i++) if (tasks[i] == running) { tasks[i] = tasks[--count]; break; }
        fold_number(task_off_stack(running));
        task_free(running);
    }
}

int main(void) {
    sched_init();
    for (cpu = 1; cpu < CPUS; cpu++) task_register_ap_core();
    rng_seed(31);
    for (int round = 0; round < 40; round++) {
        for (int i = 0; i < 1000; i++) {
            step();
            fold_number(task_current_id());
        }
        task_info_t all[MOST + 2 * CPUS];
        int n = task_snapshot(all, MOST + 2 * CPUS);
        for (int i = 0; i < n; i++) {
            fold_number(all[i].id);
            fold_number(all[i].state);
            fold_number((int64_t)all[i].run_ms);
            fold_number((int64_t)all[i].nswitch);
            fold_number(all[i].policy);
        }
        for (int i = 0; i < count; i++) {
            fold_number((int64_t)tasks[i]->vruntime);
            fold_number((int64_t)tasks[i]->nvcsw);
            fold_number((int64_t)tasks[i]->nivcsw);
            fold_number(tasks[i]->wake_pending);
        }
        fold_number(task_runnable_count());
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
