#include "record.h"
#define fd_set own_fd_set
#define timeval own_timeval
#define timespec own_timespec
#include "procfs.h"
#include "blockdev.h"
#include "virtio_gpu.h"
#include "task.h"
#include "vmm.h"
#include "ksyms.h"

typedef struct app app_t;
int smp_cpu_count = 1, smp_selftest_cores = 4, smp_selftest_ok = 1;
const struct ksym ksyms[1]; const int ksyms_count = 0;
static uint64_t values[64];
uint64_t pmm_total_bytes(void) { return values[0] + values[1]; }
uint64_t pmm_free_bytes(void) { return values[0]; }
uint64_t timer_ms(void) { return values[2]; }
uint64_t rtc_unix(void) { return values[3]; }
int task_count(void) { return values[4] % 100; }
int task_runnable_count(void) { return values[5] % 100; }
int task_blocked_count(void) { return values[6] % 100; }
uint64_t task_ctxt_count(void) { return values[7]; }
uint64_t task_total_spawned(void) { return values[8] % 100000; }
uint64_t task_idle_ms(void) { return values[9] / 2; }
uint64_t task_idle_hlt_ms(void) { return values[9] - values[9] / 2; }
void task_loadavg(uint64_t *out) { for (int i = 0; i < 3; i++) out[i] = values[10 + i] % 20000; }
void task_percore_times(int cpu, uint64_t *user, uint64_t *system, uint64_t *idle) {
    *user = values[13 + cpu * 3];
    *system = values[14 + cpu * 3];
    *idle = values[15 + cpu * 3];
}
uint64_t irq_count(int line) { return values[40 + line] % 3 ? values[40 + line] : 0; }
static const char *const titles[] = { "shell", "a program", "x" };
int task_snapshot(task_info_t *out, int most) {
    int count = 3 + values[5] % 5;
    for (int i = 0; i < count && i < most; i++) {
        uint64_t v = values[20 + i];
        out[i] = (task_info_t){ .id = i + 1, .state = v % 6, .proc = i % 4 ? (void *)titles[i % 3] : 0, .run_ms = v >> 8 & 0xFFFFFF,
            .nswitch = v >> 20 & 0xFFFFF, .rq_wait_ms = v >> 30 & 0xFFFF, .wchan = v & 64 ? v : 0, .nice = (int)(v >> 12 & 31) - 16,
            .policy = v >> 40 & 3, .rt_priority = v >> 44 & 63 };
    }
    return count;
}
const char *ksym_lookup(unsigned long address, unsigned long *offset) { *offset = 0; return 0; }
int task_current_id(void) { return 2; }
const char *app_title(app_t *a) { return (const char *)a; }
const char *app_arg(app_t *a) { return values[30] & 1 ? "--quiet" : ""; }
const char *app_cwd_str(app_t *a) { return "/disk2/home"; }
const char *app_exe_str(app_t *a) { return "/disk2/bin/x"; }
void *app_task(app_t *a) {
    static task_t task;
    task.utime_ms = values[31];
    task.stime_ms = values[32];
    task.nice = (int)(values[33] % 40) - 20;
    return &task;
}
uint64_t app_cr3(app_t *a) { return 0; }
void vmm_wss(uint64_t space, vmm_wss_t *out) {
    *out = (vmm_wss_t){ values[34] % 100000, values[35] % 1000, values[36] % 1000, values[37] % 1000 };
}
uint64_t app_heap_bytes(app_t *a) { return values[38] % 100000000; }
int app_ppid(app_t *a) { return 1; }
int app_pgid_of(app_t *a) { return 2; }
int app_sid_of(app_t *a) { return 3; }
void app_faults(app_t *a, uint64_t *minor, uint64_t *major) { *minor = values[39]; *major = values[40]; }
void app_io_counts(app_t *a, uint64_t *read, uint64_t *written) { *read = values[41]; *written = values[42]; }
static uint8_t memory[4096];
uint64_t vmm_translate_in(uint64_t space, uint64_t address) { return address % 7 ? address % 4096 + 1 : 0; }
static struct registers frame;
struct registers *task_uframe(task_t *task) { return values[43] & 1 ? &frame : 0; }
int app_sstep_get(app_t *a, uint64_t *out, int most) {
    int count = values[44] % 5;
    for (int i = 0; i < count; i++) out[i] = values[45 + i];
    return count;
}
#undef hhdm
#define hhdm(address) (memory + (address) - 1)
int virtio_gpu_has_3d(void) { return values[62] % 3 == 0; }
int nvgpu_drm_ok(void) { return values[62] % 3 == 1; }
void nvgpu_pci_bdf(unsigned *bus, unsigned *slot, unsigned *function) { *bus = values[61] % 256; *slot = values[60] % 32; *function = values[59] % 8; }
uint32_t nvgpu_pci_cfg(unsigned offset) { return (uint32_t)values[offset / 4]; }
#define UNUSED(name) _Pragma(#name)
UNUSED(weak aml_count) UNUSED(weak aml_obj) UNUSED(weak app_current) UNUSED(weak app_format_auxv) UNUSED(weak app_format_fds) UNUSED(weak app_format_limits) UNUSED(weak app_format_maps) UNUSED(weak app_format_pagemap)
UNUSED(weak app_format_smaps) UNUSED(weak app_is_pledged) UNUSED(weak app_oom_adj_get) UNUSED(weak app_oom_adj_set)
UNUSED(weak app_oom_kill) UNUSED(weak app_oom_score_of) UNUSED(weak app_pledge_format) UNUSED(weak app_promises)
UNUSED(weak app_request_kill) UNUSED(weak app_set_traced) UNUSED(weak app_sigfd_read) UNUSED(weak app_vma_count)
UNUSED(weak blockdev_cache_format) UNUSED(weak blockdev_count) UNUSED(weak blockdev_format) UNUSED(weak blockdev_get)
UNUSED(weak bpf_format) UNUSED(weak cas_format) UNUSED(weak clip_get) UNUSED(weak clip_set) UNUSED(weak eventfd_format) UNUSED(weak flock_format) UNUSED(weak fsevents_format) UNUSED(weak fw_control) UNUSED(weak fw_format)
UNUSED(weak kheap_kasan_stats) UNUSED(weak klog_copy) UNUSED(weak klog_write) UNUSED(weak kprintf) UNUSED(weak mbox_format) UNUSED(weak measure_format) UNUSED(weak module_list) UNUSED(weak mqueue_format) UNUSED(weak net_proc)
UNUSED(weak notify_format) UNUSED(weak prof_control) UNUSED(weak prof_format) UNUSED(weak random_bytes) UNUSED(weak shm_format) UNUSED(weak strace_format) UNUSED(weak swap_format) UNUSED(weak syscall_histogram_format) UNUSED(weak sysv_msg_format) UNUSED(weak sysv_sem_format) UNUSED(weak sysv_shm_format) UNUSED(weak task_cont) UNUSED(weak task_stop) UNUSED(weak unix_format) UNUSED(weak vfs_binds_format) UNUSED(weak vmm_clear_accessed)
#include "procfs.c"

static void show(const char *path) {
    static char out[65536];
    long len = procfs_read(path, out, sizeof out);
    fold_number(len);
    if (len > 0) fold(out, len);
}
static void round_of(const char *const *paths, int count, const char *name) {
    for (int i = 0; i < count; i++) show(paths[i]);
    record_fold(name);
}

int main(void) {
    static const char *const kernel[] = { "/proc/meminfo", "/proc/uptime", "/proc/loadavg", "/proc/processes", "/proc/stat", "/proc/interrupts", "/proc/sched" };
    static const char *const process[] = { "/proc/2/io", "/proc/2/statm", "/proc/2/wss", "/proc/2/stat", "/proc/2/regs", "/proc/2/sstrace",
        "/proc/2/mem/40000010/40", "/proc/2/mem/40000ffc", "/proc/2/mem/4000000a/999", "/proc/2/mounts", "/proc/2/mountinfo", "/proc/mounts" };
    static const char *const card[] = { "/sys/dev/char/226:128/device/uevent", "/sys/dev/char/226:128/device/vendor", "/sys/dev/char/226:128/device/device",
        "/sys/dev/char/226:128/device/revision", "/sys/dev/char/226:128/device/subsystem_vendor", "/sys/dev/char/226:128/device/subsystem_device" };
    rng_seed(40);
    for (int i = 0; i < 4096; i++) memory[i] = rng_next();
    for (int round = 0; round < 60; round++) {
        char name[40];
        for (int i = 0; i < 64; i++) {
            uint64_t any = rng_next();
            values[i] = any >> (16 + rng_below(40));
        }
        uint64_t *words = (uint64_t *)&frame;
        for (unsigned i = 0; i < sizeof frame / 8; i++) words[i] = values[i % 64] * 0x9E3779B97F4A7C15ull;
        smp_cpu_count = 1 + round % 4;
        sprintf(name, "kernel %d", round);
        round_of(kernel, 7, name);
        sprintf(name, "process %d", round);
        round_of(process, 12, name);
        sprintf(name, "card %d", round);
        round_of(card, 6, name);
    }
    return 0;
}
