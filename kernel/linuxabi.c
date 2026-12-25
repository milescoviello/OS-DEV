#include "interrupts.h"
#include "gdt.h"
#include "console.h"
#include "smp.h"
#include "task.h"
#include "lxerrno.h"
#include "wayland.h"
#include "vmm.h"
#include "app.h"
#include "drm.h"
#include "flock.h"
#include "rtc.h"
#include "random.h"
#include "vfs.h"
#include "blockdev.h"
#include "pipe.h"
#include "timer.h"
#include "pmm.h"
#include "kheap.h"
#include "syscall.h"
#include <stdint.h>
#include "pty.h"

#define MSR_EFER            0xC0000080u
#define   EFER_SCE          (1u << 0)
#define MSR_STAR            0xC0000081u
#define MSR_LSTAR           0xC0000082u
#define MSR_SFMASK          0xC0000084u
#define MSR_GS_BASE         0xC0000101u
#define MSR_KERNEL_GS_BASE  0xC0000102u

static inline uint64_t rdmsr(uint32_t m) {
    uint32_t lo, hi;
    __asm__ volatile("rdmsr" : "=a"(lo), "=d"(hi) : "c"(m));
    return ((uint64_t)hi << 32) | lo;
}
static inline void wrmsr(uint32_t m, uint64_t v) {
    __asm__ volatile("wrmsr" : : "c"(m), "a"((uint32_t)v), "d"((uint32_t)(v >> 32)));
}

#define LX_MAXCPUS 16
struct lx_percpu {
    uint64_t kernel_rsp;
    uint64_t user_rsp_scratch;
} __attribute__((aligned(64)));
static struct lx_percpu lx_pc[LX_MAXCPUS];

void linux_abi_set_kernel_rsp(int cpu, uint64_t rsp) {
    int i = cpu & (LX_MAXCPUS - 1);
    lx_pc[i].kernel_rsp = rsp;

    if (rdmsr(MSR_GS_BASE) != (uint64_t)&lx_pc[i])
        wrmsr(MSR_GS_BASE, (uint64_t)&lx_pc[i]);
}

extern void linux_syscall_entry(void);

void linux_abi_init_this_cpu(void) {
    int cpu = smp_current_cpu() & (LX_MAXCPUS - 1);

    wrmsr(MSR_GS_BASE, (uint64_t)&lx_pc[cpu]);

    wrmsr(MSR_STAR, ((uint64_t)KERNEL_CS << 32) | ((uint64_t)KERNEL_CS << 48));

    wrmsr(MSR_LSTAR, (uint64_t)linux_syscall_entry);

    wrmsr(MSR_SFMASK, 0x200 | 0x100 | 0x400 | 0x4000 | 0x40000 );

    wrmsr(MSR_EFER, rdmsr(MSR_EFER) | EFER_SCE);
}

#define LXS_read           0
#define LXS_write          1
#define LXS_close          3
#define LXS_brk           12
#define APP_NSIG_LX 65
static inline uint64_t lx_sigset_in(uint64_t user)  { return user << 1; }
static inline uint64_t lx_sigset_out(uint64_t mine) { return mine >> 1; }
#define LXS_rt_sigaction  13
#define LXS_rt_sigprocmask 14
#define LXS_rt_sigreturn_  15
#define LXS_pause_         34
#define LXS_rt_sigpending_ 127
#define LXS_rt_sigsuspend_ 130
#define LXS_ioctl         16
#define LXS_readv         19
#define LXS_preadv       295
#define LXS_pwritev      296
#define LXS_preadv2      327
#define LXS_pwritev2     328
#define LXS_writev        20
#define LXS_getpid        39
#define LXS_exit          60
#define LXS_arch_prctl   158
#define LXS_set_tid_address 218
#define LXS_exit_group   231
#define LXS_getrandom    318

#define LXS_mmap           9
#define LXS_mprotect      10
#define LXS_munmap        11
#define LXS_uname         63
#define LXS_readlink      89
#define LXS_sysinfo       99
#define LXS_getuid       102
#define LXS_getpeername_  52
#define LXS_statfs_      137
#define LXS_fstatfs_     138
#define LXS_getresuid_   118
#define LXS_getresgid_   120
#define LXS_fallocate_   285
#define LXS_inotify_init1_ 294
#define LXS_getgid       104
#define LXS_geteuid      107
#define LXS_getegid      108
#define LXS_clock_gettime 228
#define LXS_readlinkat   267
#define LXS_set_robust_list 273
#define LXS_prlimit64    302
#define LXS_rseq         334
#define LXS_getcpu_      309
#define LXS_fstat          5
#define LXS_getrandom_    318
#define LXS_openat_      257
#define LXS_open_          2
#define LXS_sigaltstack_ 131
#define LXS_close_range_ 436
#define LXS_read_          0
#define LXS_close_         3
#define LXS_lseek_         8
#define LXS_getdents64   217
#define LXS_newfstatat   262
#define LXS_stat_          4
#define LXS_lstat_         6
#define LXS_fsync_        74
#define LXS_fdatasync_    75
#define LXS_rename_       82
#define LXS_link_         86
#define LXS_symlink_      88
#define LXS_linkat_      265
#define LXS_symlinkat_   266
#define LXS_utimensat_   280
#define LXS_pidfd_open_  434
#define LXS_unlink_       87
#define LXS_unlinkat_    263
#define LXS_pread64_      17
#define LXS_pwrite64_     18
#define LXS_access_       21
#define LXS_faccessat_   269
#define LXS_clone_        56
#define LXS_fork_         57
#define LX_CLONE_VM   0x00000100
#define LX_CLONE_THREAD 0x00010000
#define LX_CLONE_VFORK  0x00004000
#define LXS_vfork_        58
#define LXS_execve_       59
#define LX_WNOHANG        1
#define LX_WNOWAIT        0x01000000
#define LXS_wait4_        61
#define LXS_waitid_      247
#define LXS_fchown_       93
#define LXS_pipe_         22
#define LXS_pipe2_       293
#define LXS_dup2_         33
#define LXS_dup3_        292
#define LXS_dup_          32
#define LXS_getppid_     110
#define LXS_fcntl_        72
#define LXS_flock_        73
#define LXS_getrusage_    98
#define LXS_time_        201
#define LXS_getcwd_       79
#define LXS_chmod_        90
#define LXS_fchmod_       91
#define LXS_fchmodat_    268
#define LXS_umask_        95
#define LXS_clone3_      435
#define LXS_sysinfo_      99
#define LXS_gettimeofday_ 96
#define LXS_futex_       202
#define LXS_gettid_      186
#define LXS_madvise_      28
#define LXS_mremap_       25
#define LXS_prctl_       157
#define LXS_capget_      125
#define LXS_socket_       41
#define LXS_connect_      42
#define LXS_accept_       43
#define LXS_accept4_     288
#define LXS_bind_         49
#define LXS_listen_       50
#define LXS_socketpair_   53
#define LXS_getsockname_  51
#define LXS_setsockopt_   54
#define LXS_getsockopt_   55
#define LXS_shutdown_     48
#define LXS_sendto_       44
#define LXS_recvfrom_     45
#define LXS_sendmsg_      46
#define LXS_recvmsg_      47
#define LXS_recvmmsg_    299
#define LXS_sendmmsg_    307
#define LXS_memfd_create_ 319
#define LXS_ftruncate_    77
#define LXS_readahead_   187
#define LXS_sendfile_     40
#define LXS_fadvise64_   221
#define LXS_nanosleep_    35
#define LXS_clock_nanosleep_ 230
#define LXS_statx_       332
#define LXS_sched_getaffinity_ 204
#define LXS_sched_setparam_    142
#define LXS_getpriority_ 140
#define LXS_setpriority_ 141
#define LXS_sched_getparam_    143
#define LXS_sched_setscheduler_ 144
#define LXS_sched_getscheduler_ 145
#define LXS_clock_getres_ 229
#define LXS_epoll_create1_ 291
#define LXS_epoll_ctl_   233
#define LXS_epoll_wait_  232
#define LXS_sched_yield_  24
#define LXS_epoll_pwait2_ 441
#define LXS_inotify_add_watch_ 254
#define LXS_inotify_rm_watch_  255
#define LXS_epoll_pwait_ 281
#define LXS_eventfd_     284
#define LXS_eventfd2_    290
#define LXS_timerfd_create_  283
#define LXS_timerfd_settime_ 286
#define LXS_timerfd_gettime_ 287
#define LXS_msync_            26
#define LXS_poll_          7
#define LXS_ppoll_       271
#define LXS_chdir_        80
#define LXS_tgkill_      234
#define LXS_tkill_       200
#define LXS_mkdir_        83
#define LXS_mkdirat_     258
#define LXS_rmdir_        84
#define LXS_fchdir_       81
#define LXS_kill_         62

#define LXO_WRONLY   01
#define LXO_RDWR     02
#define LXO_CREAT   0100
#define LXO_TRUNC  01000
#define LXO_APPEND 02000
#define LXO_NONBLOCK 04000
#define LXO_CLOEXEC 02000000
#define LXO_EXCL       0200
#define LXO_DIRECTORY  0200000
#define LXO_NOFOLLOW   0400000

#define LXST_SIZE     144
#define LXST_O_DEV      0
#define LX_FAKE_DEV_MAJOR 8u
#define LX_FAKE_DEV_MINOR 1u
#define LX_FAKE_DEV (((uint64_t)LX_FAKE_DEV_MAJOR << 8) | (uint64_t)LX_FAKE_DEV_MINOR)
#define LXST_O_INO      8
#define LXST_O_NLINK   16
#define LXST_O_MODE    24
#define LXST_O_UID     28
#define LXST_O_GID     32
#define LXST_O_RDEV    40
#define LXST_O_SIZE    48
#define LXST_O_BLKSIZE 56
#define LXST_O_BLOCKS  64
#define LXST_O_ATIME   72
#define LXST_O_MTIME   88
#define LXST_O_CTIME  104
#define LX_S_IFCHR  0020000
#define LX_S_IFREG  0100000

#define LX_MAP_SHARED    0x01
#define LX_MAP_PRIVATE   0x02
#define LX_MAP_FIXED     0x10
#define LX_MAP_ANONYMOUS 0x20

#define ARCH_SET_FS 0x1002

int g_lx_systrace;
static void lx_trace_on_error(const char *b, unsigned long n);
static int g_lx_statfail;

#define LX_MSG_STAGE 8192
unsigned long g_scm_held_back;
#define LX_MSG_IOV   64
static long lx_fd_err(long rc) {
    if (rc == APP_FD_EAGAIN) return -(long)LX_EAGAIN;
    if (rc == APP_FD_EPIPE)  return -(long)LX_EPIPE;
    if (rc == APP_FD_EISDIR) return -(long)LX_EISDIR;
    return -(long)LX_EBADF;
}
static long g_epoll_lastk = -1;
int g_lx_mmap_trace;
#define LX_ROOT     "/disk2"
#define LX_ROOT_LEN 6

static int lx_is_synth(const char *p) {
    const char *pre[] = { "/proc/", "/dev/", "/sys/", 0 };
    for (int i = 0; pre[i]; i++) {
        int j = 0; while (pre[i][j] && p[j] == pre[i][j]) j++;
        if (!pre[i][j]) return 1;
    }
    return 0;
}

static const char *lx_proc_self_tail(const char *p);

static const char *lx_fd_prefix_rewrite(const char *p, char *out, int max) {
    const char *pp = lx_proc_self_tail(p);
    if (!pp || pp[0] != 'f' || pp[1] != 'd' || pp[2] != '/') return 0;
    int fd = 0, k = 3, any = 0;
    while (pp[k] >= '0' && pp[k] <= '9') { fd = fd * 10 + (pp[k] - '0'); k++; any = 1; }
    if (!any || pp[k] != '/') return 0;
    const char *base = app_fd_path_of(fd);
    if (!base || !base[0]) return 0;
    int n = 0;
    while (base[n] && n < max - 1) { out[n] = base[n]; n++; }
    if (n && out[n - 1] == '/') n--;
    for (const char *t = pp + k; *t && n < max - 1; t++) out[n++] = *t;
    out[n] = 0;
    return out;
}

static unsigned long g_path_trunc;
unsigned long lx_path_truncations(void) { return g_path_trunc; }
static const char g_lx_toolong[] = "/proc/.path-too-long";
static const char *lx_path_truncated(const char *want, const char *got, int max) {
    g_path_trunc++;
    if (g_path_trunc > 8) return g_lx_toolong;
    int n = 0; while (want && want[n]) n++;
    app_t *a = app_current();
    kprintf("[linuxabi] path TRUNCATED #%lu by pid %d: %d chars asked for, %d is the limit "
            "(+%d for the mount prefix) -- REFUSED, since the cut-off name is a different file.\n"
            "           wanted \"%s\"\n           cut to \"%s\"\n",
            g_path_trunc, a ? app_pid_of(a) : -1, n, max - 1, LX_ROOT_LEN,
            want ? want : "(null)", got ? got : "(null)");
    return g_lx_toolong;
}

static const char *lx_xlate(const char *p, char *out, int max) {
    if (!p) return p;
    int n = 0;
    if (p[0] == '/') {
        const char *rw = lx_fd_prefix_rewrite(p, out, max);
        if (rw) {
            static int told;
            if (++told <= 3)
                kprintf("[linuxabi] \"%s\" names a held descriptor -- it is \"%s\"\n", p, rw);
            return rw;
        }
    }
    if (p[0] == '/') {
        if (lx_is_synth(p)) return p;
        for (const char *r = LX_ROOT; *r && n < max - 1; r++) out[n++] = *r;
        int pi = 0;
        for (; p[pi] && n < max - 1; pi++) out[n++] = p[pi];
        out[n] = 0;
        if (p[pi]) return lx_path_truncated(p, out, max);
        while (n > 1 && out[n - 1] == '/') out[--n] = 0;
        return out;
    }
    while (p[0] == '.' && p[1] == '/') p += 2;
    const char *cwd = app_cwd_str(app_current());
    if (!cwd || !cwd[0]) cwd = LX_ROOT;
    int ci; for (ci = 0; cwd[ci] && n < max - 1; ci++) out[n++] = cwd[ci];
    if (n && out[n - 1] != '/' && n < max - 1) out[n++] = '/';
    int ri; for (ri = 0; p[ri] && n < max - 1; ri++) out[n++] = p[ri];
    out[n] = 0;
    if (cwd[ci] || p[ri]) return lx_path_truncated(p, out, max);
    while (n > 1 && out[n - 1] == '/') out[--n] = 0;
    return out;
}

#define LX_AT_FDCWD (-100)
#define LX_AT_SYMLINK_NOFOLLOW 0x100
#define LX_AT_EMPTY_PATH 0x1000
#define LX_STRMAX     4096u

#define LX_DSNAP_N 8
static struct { int pid, fd; char path[128]; vfs_dirent *ents; int n; unsigned long used; } g_dsnap[LX_DSNAP_N];
static volatile int g_dsnap_lk;
static unsigned long g_dsnap_clk;
static uint64_t dsnap_lock(void) {
    uint64_t f; __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    while (__atomic_exchange_n(&g_dsnap_lk, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    return f;
}
static void dsnap_unlock(uint64_t f) {
    __atomic_store_n(&g_dsnap_lk, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
}
static int dsnap_key(int i, int pid, int fd, const char *path) {
    if (!g_dsnap[i].ents || g_dsnap[i].pid != pid || g_dsnap[i].fd != fd) return 0;
    int k = 0; while (path[k] && g_dsnap[i].path[k] == path[k]) k++;
    return path[k] == 0 && g_dsnap[i].path[k] == 0;
}
static vfs_dirent *dsnap_take(int pid, int fd, const char *path, int *n) {
    uint64_t f = dsnap_lock();
    vfs_dirent *e = 0;
    for (int i = 0; i < LX_DSNAP_N; i++)
        if (dsnap_key(i, pid, fd, path)) { e = g_dsnap[i].ents; *n = g_dsnap[i].n; g_dsnap[i].ents = 0; break; }
    dsnap_unlock(f);
    return e;
}
static vfs_dirent *dsnap_put(int pid, int fd, const char *path, vfs_dirent *e, int n) {
    int pl = 0; while (path[pl]) pl++;
    if (pl >= (int)sizeof g_dsnap[0].path) return e;
    uint64_t f = dsnap_lock();
    int slot = -1; unsigned long oldest = ~0ul;
    for (int i = 0; i < LX_DSNAP_N; i++) {
        if (!g_dsnap[i].ents) { slot = i; break; }
        if (g_dsnap[i].used < oldest) { oldest = g_dsnap[i].used; slot = i; }
    }
    vfs_dirent *old = g_dsnap[slot].ents;
    g_dsnap[slot].ents = e; g_dsnap[slot].n = n; g_dsnap[slot].pid = pid; g_dsnap[slot].fd = fd;
    for (int k = 0; k <= pl; k++) g_dsnap[slot].path[k] = path[k];
    g_dsnap[slot].used = ++g_dsnap_clk;
    dsnap_unlock(f);
    return old;
}
#define LX_ARGSTRMAX  131072u
static int lx_res_seen;
static void lx_resolver_watch(const char *up) {
    if (lx_res_seen >= 120 || !up) return;
    static const char *const names[] = { "resolv.conf", "nsswitch.conf",
                                         "/etc/hosts", "nss_", "nscd", "host.conf",
                                         "prefs.js", "greprefs", "defaults/pref",
                                         "channel-prefs", "omni.ja" };
    for (unsigned i = 0; i < sizeof names / sizeof names[0]; i++) {
        for (const char *h = up; *h; h++) {
            const char *a = h, *b = names[i];
            while (*b && *a == *b) { a++; b++; }
            if (!*b) { lx_res_seen++;
                       kprintf("[resolver] the guest asked for \"%s\"\n", up);
                       return; }
        }
    }
}

static const char *lx_xlate_at(long dirfd, const char *up, char *out, int max) {
    lx_resolver_watch(up);
    if (!up) return lx_xlate(up, out, max);
    if (up[0] == '/' || dirfd == LX_AT_FDCWD) return lx_xlate(up, out, max);
    const char *base = app_fd_path_of((int)dirfd);
    if (!base) return lx_xlate(up, out, max);
    int p = 0;
    while (base[p] && p < max - 2) { out[p] = base[p]; p++; }
    int btrunc = base[p] ? 1 : 0;
    if (p && out[p - 1] != '/') out[p++] = '/';
    const char *u = up;
    while (u[0] == '.' && u[1] == '/') u += 2;
    int k; for (k = 0; u[k] && p < max - 1; k++) out[p++] = u[k];
    out[p] = 0;
    if (btrunc || u[k]) return lx_path_truncated(up, out, max);
    return out;
}

struct lx_iovec { void *iov_base; unsigned long iov_len; };

volatile unsigned long lx_syscall_count, lx_unknown_count;
static int64_t g_lx_boot_unix;

static int64_t lx_realtime_sec(void) {
    uint64_t ms = timer_ms();
    if (!g_lx_boot_unix) g_lx_boot_unix = (int64_t)rtc_unix() - (int64_t)(ms / 1000);
    return g_lx_boot_unix + (int64_t)(ms / 1000);
}

#define LXRING_N 4096
#define LX_INFLIGHT 0xB10CEDB10CEDB10Cull
struct lxring_ent { uint32_t nr; int tid; int pid; unsigned long seq; uint64_t a1, a2, a3, ret; char path[56]; };
static struct lxring_ent g_lxring[LXRING_N];
static unsigned long g_lxring_i;

static int lx_path_arg(uint32_t nr) {
    switch (nr) {
        case 2: case 4: case 6: case 21: case 59: case 83: case 84: case 87:
        case 89: case 90: case 133: case 161:
            return 1;
        case 257: case 258: case 262: case 263: case 269: case 267: case 332:
            return 2;
        default: return 0;
    }
}

static int lx_user_mapped(uint64_t p, uint64_t n) {
    for (uint64_t a = p & ~(uint64_t)0xFFF; a < p + n; a += 0x1000)
        if (!vmm_translate(a)) return 0;
    return 1;
}

void lx_user_backtrace(struct registers *r) {
    kprintf("[linuxabi] user backtrace: rip=%lx rsp=%lx rbp=%lx\n", r->rip, r->rsp, r->rbp);
    uint64_t rbp = r->rbp, prev = 0;
    for (int f = 0; f < 16; f++) {
        if (rbp <= prev || (rbp & 7) || !lx_user_mapped(rbp, 16)) break;
        uint64_t ret = ((const uint64_t *)rbp)[1];
        if (!ret) break;
        kprintf("    [%d] %lx\n", f, ret);
        prev = rbp;
        rbp = ((const uint64_t *)rbp)[0];
    }
    kprintf("[linuxabi] stack scan (executable-looking words):\n");
    struct app *a = app_current();
    int shown = 0;
    for (uint64_t sp = r->rsp; sp < r->rsp + 1024 && shown < 24; sp += 8) {
        if (!lx_user_mapped(sp, 8)) break;
        uint64_t w = *(const uint64_t *)sp;
        if (w < 0x1000) continue;
        int exec = 0;
        for (int i = 0; a && i < app_vma_count(a); i++) {
            uint64_t st, ln; int prot;
            if (app_vma_info(a, i, &st, &ln, &prot) != 0) continue;
            if (w >= st && w < st + ln && (prot & 0x4)) { exec = 1; break; }
        }
        if (exec) { kprintf("    +%lu: %lx\n", sp - r->rsp, w); shown++; }
    }
}

const char *lx_syscall_name(unsigned long nr);
unsigned long lx_syscalls_made(void) { return lx_syscall_count; }

unsigned long g_syscnt[512];
uint64_t g_syscycles[512];
void lx_syscall_time_top(int howmany) {
    static uint64_t prev[512];
    uint64_t d[512], tot = 0;
    for (int i = 0; i < 512; i++) {
        d[i] = g_syscycles[i] > prev[i] ? g_syscycles[i] - prev[i] : 0;
        prev[i] = g_syscycles[i];
        tot += d[i];
    }
    if (!tot) { kprintf("[syscost] no time accounted since the last sample\n"); return; }
    uint64_t cpm = timer_cycles_per_ms();
    if (!cpm) cpm = 1;
    kprintf("[syscost] thread-time in syscalls since the last sample: %lums total, worst:",
            (unsigned long)(tot / cpm));
    for (int k = 0; k < howmany; k++) {
        int best = -1; uint64_t bn = 0;
        for (int i = 0; i < 512; i++) if (d[i] > bn) { bn = d[i]; best = i; }
        if (best < 0 || !bn) break;
        kprintf(" %s(%d)=%lums", lx_syscall_name((unsigned long)best), best,
                (unsigned long)(bn / cpm));
        d[best] = 0;
    }
    kprintf("\n");
}
void lx_syscall_top(int howmany) {
    static unsigned long prev[512];
    unsigned long d[512]; unsigned long tot = 0;
    for (int i = 0; i < 512; i++) {
        d[i] = g_syscnt[i] > prev[i] ? g_syscnt[i] - prev[i] : 0;
        prev[i] = g_syscnt[i];
        tot += d[i];
    }
    if (!tot) { kprintf("[syswhat] no syscalls since the last sample\n"); return; }
    kprintf("[syswhat] busiest syscalls since the last sample (of %lu):", tot);
    for (int k = 0; k < howmany; k++) {
        int best = -1; unsigned long bn = 0;
        for (int i = 0; i < 512; i++) if (d[i] > bn) { bn = d[i]; best = i; }
        if (best < 0 || !bn) break;
        kprintf(" %s(%d)=%lu", lx_syscall_name((unsigned long)best), best, bn);
        d[best] = 0;
    }
    kprintf("\n");
}

void lx_trace_dump_pid(const char *why, unsigned long want, int only_pid);
void lx_trace_dump_last(const char *why, unsigned long want) { lx_trace_dump_pid(why, want, 0); }

void lx_trace_dump_tid(const char *why, unsigned long want, int only_tid) {
    unsigned long have = g_lxring_i < LXRING_N ? g_lxring_i : LXRING_N;
    unsigned long start = have, found = 0;
    kprintf("[linuxabi] last syscalls by TID %d before %s (oldest first):\n", only_tid, why);
    for (unsigned long k = 0; k < have && found < (want ? want : have); k++) {
        struct lxring_ent *e = &g_lxring[(g_lxring_i - 1 - k) & (LXRING_N - 1)];
        if (e->tid == only_tid) { found++; start = have - 1 - k; }
    }
    if (!found) { kprintf("   (this thread made no syscall in the last %lu)\n", have); return; }
    for (unsigned long k = start; k < have; k++) {
        struct lxring_ent *e = &g_lxring[(g_lxring_i - have + k) & (LXRING_N - 1)];
        if (e->tid != only_tid) continue;
        if (e->ret == LX_INFLIGHT)
            kprintf("   %lu(%lx, %lx, %lx) = <still blocked in this call>%s%s\n",
                    (unsigned long)e->nr, e->a1, e->a2, e->a3,
                    e->path[0] ? "  " : "", e->path);
        else
            kprintf("   %lu(%lx, %lx, %lx) = %lx%s%s\n",
                    (unsigned long)e->nr, e->a1, e->a2, e->a3, e->ret,
                    e->path[0] ? "  " : "", e->path);
    }
}

#define LXRING_DUMP_DEFAULT 96
void lx_trace_dump_pid(const char *why, unsigned long want, int only_pid) {
    unsigned long have = g_lxring_i < LXRING_N ? g_lxring_i : LXRING_N;
    unsigned long n = have;
    if (!only_pid) {
        if (!want) want = LXRING_DUMP_DEFAULT;
        if (n > want) n = want;
    }
    if (only_pid) {
        unsigned long shown = 0;
        kprintf("[linuxabi] last syscalls by pid %d before %s (oldest first):\n", only_pid, why);
        unsigned long start = have, found = 0;
        for (unsigned long k = 0; k < have && found < (want ? want : have); k++) {
            struct lxring_ent *e = &g_lxring[(g_lxring_i - 1 - k) & (LXRING_N - 1)];
            if (e->pid == only_pid) { found++; start = have - 1 - k; }
        }
        for (unsigned long k = start; k < have; k++) {
            struct lxring_ent *e = &g_lxring[(g_lxring_i - have + k) & (LXRING_N - 1)];
            if (e->pid != only_pid) continue;
            if (e->ret == LX_INFLIGHT) {
                if (e->path[0]) kprintf("   t%d %u(%lx, %lx, %lx) = <still blocked in this call>  \"%s\"\n", e->tid, e->nr, e->a1, e->a2, e->a3, e->path);
                else            kprintf("   t%d %u(%lx, %lx, %lx) = <still blocked in this call>\n", e->tid, e->nr, e->a1, e->a2, e->a3);
            } else if (e->path[0]) kprintf("   t%d %u(%lx, %lx, %lx) = %lx  \"%s\"\n", e->tid, e->nr, e->a1, e->a2, e->a3, e->ret, e->path);
            else            kprintf("   t%d %u(%lx, %lx, %lx) = %lx\n", e->tid, e->nr, e->a1, e->a2, e->a3, e->ret);
            shown++;
        }
        if (!shown) kprintf("   (no entries for pid %d are left in the ring -- another process filled it)\n", only_pid);
        return;
    }
    kprintf("[linuxabi] last %lu syscalls before %s (oldest first):\n", n, why);
    for (unsigned long k = 0; k < n; k++) {
        struct lxring_ent *e = &g_lxring[(g_lxring_i - n + k) & (LXRING_N - 1)];
        if (e->ret == LX_INFLIGHT) {
            if (e->path[0]) kprintf("   t%d %u(%lx, %lx, %lx) = <still blocked in this call>  \"%s\"\n", e->tid, e->nr, e->a1, e->a2, e->a3, e->path);
            else            kprintf("   t%d %u(%lx, %lx, %lx) = <still blocked in this call>\n", e->tid, e->nr, e->a1, e->a2, e->a3);
        } else if (e->path[0]) kprintf("   t%d %u(%lx, %lx, %lx) = %lx  \"%s\"\n", e->tid, e->nr, e->a1, e->a2, e->a3, e->ret, e->path);
        else            kprintf("   t%d %u(%lx, %lx, %lx) = %lx\n", e->tid, e->nr, e->a1, e->a2, e->a3, e->ret);
    }
}

#define LX_WATCH_N 6
static int g_watch_fd[LX_WATCH_N];
static int g_watch_n;
void lx_watch_fd(int fd) {
    for (int i = 0; i < g_watch_n; i++) if (g_watch_fd[i] == fd) return;
    if (g_watch_n < LX_WATCH_N) g_watch_fd[g_watch_n++] = fd;
}
static int lx_watched(int fd) {
    for (int i = 0; i < g_watch_n; i++) if (g_watch_fd[i] == fd) return 1;
    return 0;
}
static void lx_unwatch(int fd) {
    for (int i = 0; i < g_watch_n; i++)
        if (g_watch_fd[i] == fd) { g_watch_fd[i] = g_watch_fd[--g_watch_n]; return; }
}
unsigned long g_html_opens, g_html_bytes, g_html_reads;
void lx_html_stats(unsigned long *opens, unsigned long *reads, unsigned long *bytes) {
    if (opens) *opens = g_html_opens;
    if (reads) *reads = g_html_reads;
    if (bytes) *bytes = g_html_bytes;
}

static void lx_watch_report(const char *what, int fd, long off, long n) {
    static int lines;
    g_html_reads++;
    if (n > 0) g_html_bytes += (unsigned long)n;
    if (lines++ > 40) return;
    if (off >= 0) kprintf("[html] %s(fd %d, off %ld) -> %ld\n", what, fd, off, n);
    else          kprintf("[html] %s(fd %d) -> %ld\n", what, fd, n);
}

static int g_fatal_pid, g_fatal_sig;
void lx_fatal_record(int pid, int sig) { g_fatal_pid = pid; g_fatal_sig = sig; }
int  lx_fatal_signal(int *pid) { if (pid) *pid = g_fatal_pid; return g_fatal_sig; }

void lx_trace_dump(const char *why) { lx_trace_dump_last(why, 0); }

const char *lx_syscall_name(unsigned long nr);
void lx_ring_top(void) {
    unsigned long have = g_lxring_i < LXRING_N ? g_lxring_i : LXRING_N;
    if (!have) return;
    static unsigned cnt[512];
    for (int i = 0; i < 512; i++) cnt[i] = 0;
    int tid0 = -1; uint64_t a1s = 0, rets = 0;
    for (unsigned long k = 0; k < have; k++) {
        struct lxring_ent *e = &g_lxring[(g_lxring_i - have + k) & (LXRING_N - 1)];
        unsigned nr = e->nr < 512 ? e->nr : 511;
        cnt[nr]++;
    }
    int best = 0;
    for (int i = 1; i < 512; i++) if (cnt[i] > cnt[best]) best = i;
    for (unsigned long k = have; k-- > 0; ) {
        struct lxring_ent *e = &g_lxring[(g_lxring_i - have + k) & (LXRING_N - 1)];
        if ((int)(e->nr < 512 ? e->nr : 511) == best) { tid0 = e->tid; a1s = e->a1; rets = e->ret; break; }
    }
    kprintf("[t]    ring sample: %u of the last %lu calls are %s(%lx...) -- e.g. tid %d got %lx\n",
            cnt[best], have, lx_syscall_name((unsigned long)best), a1s, tid0, rets);
}

void lx_trace_dump_addr(const char *why, unsigned long addr) {
    unsigned long have = g_lxring_i < LXRING_N ? g_lxring_i : LXRING_N;
    int shown = 0;
    for (unsigned long k = 0; k < have; k++) {
        struct lxring_ent *e = &g_lxring[(g_lxring_i - have + k) & (LXRING_N - 1)];
        if (!e->seq && !e->nr) continue;
        unsigned long base = 0, len = 0;
        switch (e->nr) {
        case 9:  base = e->a1; len = e->a2; break;
        case 10: base = e->a1; len = e->a2; break;
        case 11: base = e->a1; len = e->a2; break;
        case 25: base = e->a1; len = e->a2; break;
        case 28: base = e->a1; len = e->a2; break;
        default: continue;
        }
        int hit = (base && addr >= base && addr < base + len) ||
                  (e->ret != LX_INFLIGHT && (long)e->ret > 0 &&
                   addr >= e->ret && addr < e->ret + e->a2);
        if (!hit) continue;
        if (!shown)
            kprintf("[linuxabi] every VM operation this process aimed at %lx, oldest first:\n", addr);
        shown++;
        if (shown > 24) continue;
        kprintf("   t%d %s(%lx, %lx, %lx) = %lx\n", e->tid, lx_syscall_name(e->nr),
                e->a1, e->a2, e->a3, e->ret);
    }
    if (!shown)
        kprintf("[linuxabi] no mmap/munmap/mprotect covering %lx appears in the last %d "
                "syscalls -- which does NOT mean it was never mapped, only that the call "
                "that decided it is older than the ring (%s)\n",
                addr, LXRING_N, why);
    else if (shown > 24)
        kprintf("   ... and %d more\n", shown - 24);
}

void lx_trace_dump_fault(void) {
    lx_trace_dump_tid("this fault", 24, task_current_id());
    lx_trace_dump_last("a ring-3 fault (every thread)", g_lx_systrace ? 64 : 12);
}

static int g_err_traced;
static void lx_trace_on_error(const char *b, unsigned long n) {
    if (g_err_traced || !b || n < 6 || n > 4096) return;
    static const char *needles[] = { "Error", "error:", "cannot", "Cannot", "does not exist", 0 };
    for (int k = 0; needles[k]; k++) {
        const char *nd = needles[k];
        for (unsigned long i = 0; i + 5 < n; i++) {
            unsigned long j = 0;
            while (nd[j] && i + j < n && b[i + j] == nd[j]) j++;
            if (!nd[j]) {
                g_err_traced = 1;
                kprintf("[linuxabi] the program is reporting an error; the last 20 syscalls were:\n");
                lx_trace_dump_last("that error", 0);
                return;
            }
        }
    }
}

static int str_starts_lx(const char *s, const char *start) {
    while (*start) if (*s++ != *start++) return 0;
    return 1;
}
static int str_eq_lx(const char *a, const char *b) {
    int i = 0; while (a[i] && a[i] == b[i]) i++;
    return a[i] == b[i];
}
static const char *lx_proc_self_tail(const char *p) {
    const char *pre = "/proc/";
    int i = 0; while (pre[i]) { if (p[i] != pre[i]) return 0; i++; }
    const char *q = p + i;
    if (q[0] == 's' && q[1] == 'e' && q[2] == 'l' && q[3] == 'f' && q[4] == '/') return q + 5;
    int v = 0, k = 0;
    while (q[k] >= '0' && q[k] <= '9') { v = v * 10 + (q[k] - '0'); k++; }
    if (k && q[k] == '/' && v == app_current_pid()) return q + k + 1;
    return 0;
}

int g_poll_trace;
#define POLLRPT_PIDS 8
#define POLLRPT_EACH 4
static struct { int pid, n; } g_poll_rpt[POLLRPT_PIDS];
static int poll_report_ok(void) {
    int pid = app_current_pid();
    for (int i = 0; i < POLLRPT_PIDS; i++) {
        if (g_poll_rpt[i].pid == pid) {
            if (g_poll_rpt[i].n >= POLLRPT_EACH) return 0;
            g_poll_rpt[i].n++; return 1;
        }
    }
    for (int i = 0; i < POLLRPT_PIDS; i++)
        if (!g_poll_rpt[i].pid) { g_poll_rpt[i].pid = pid; g_poll_rpt[i].n = 1; return 1; }
    return 0;
}
static int g_poll_reports;
#define LX_POLL_NFDS_MAX 4096
unsigned long g_poll_nfds_refused;
long g_poll_nfds_high;

static unsigned long g_thr_calls[16];
static void lx_thread_calls_bump(void) { g_thr_calls[task_current_id() & 15]++; }
static unsigned long lx_thread_calls(void) { return g_thr_calls[task_current_id() & 15]; }

int g_lx_out_log;
unsigned long g_claude_exec_ms;
static void lx_emit(const char *b, unsigned long n) {
    app_t *dst = app_out_to();
    if (dst) { app_write_to(dst, b, (unsigned)n); return; }
    static int told_pid = -1;
    int me = app_current_pid();
    if (me != told_pid) {
        told_pid = me;
        kprintf("[app] pid %d has NO window for its output -- going to the console\n", me);
    }
    console_write_n(b, n);
}

unsigned long g_poll_naps, g_poll_nap_ms, g_poll_yields;
#define LX_NAPPERS 64
volatile unsigned char g_lx_pollnap[LX_NAPPERS];
volatile int g_lx_nappers;
unsigned long g_poll_nap_real_ms;
static inline uint64_t nap_tsc(void) {
    unsigned lo, hi; __asm__ volatile("rdtsc" : "=a"(lo), "=d"(hi));
    return ((uint64_t)hi << 32) | lo;
}
unsigned long g_poll_nap_woken, g_poll_nap_expired, g_poll_nap_late_ms;

void lx_poll_nap_sleep(int ms) {
    int slot = (int)(task_current_id() & (LX_NAPPERS - 1));
    g_lx_pollnap[slot] = 1;
    __atomic_add_fetch(&g_lx_nappers, 1, __ATOMIC_RELAXED);
    uint64_t t0 = nap_tsc();
    task_sleep_ms((uint64_t)ms);
    uint64_t cpm = timer_cycles_per_ms();
    {
        unsigned long real = cpm ? (unsigned long)((nap_tsc() - t0) / cpm) : 0;
        if (cpm && real + 1 < (unsigned long)ms) g_poll_nap_woken++;
        else {
            g_poll_nap_expired++;
            if (cpm && real > (unsigned long)ms) g_poll_nap_late_ms += real - (unsigned long)ms;
        }
    }
    if (cpm) g_poll_nap_real_ms += (unsigned long)((nap_tsc() - t0) / cpm);
    __atomic_sub_fetch(&g_lx_nappers, 1, __ATOMIC_RELAXED);
    g_lx_pollnap[slot] = 0;
}

static int lx_poll_nap(int spins) {
    if (spins < 8) { g_poll_yields++; task_yield(); return 0; }
    int ms = spins < 512 ? 1 : 5;
    g_poll_naps++;
    g_poll_nap_ms += (unsigned long)ms;
    return ms;
}

const char *lx_syscall_name(unsigned long nr) {
    switch (nr) {
    case 0: return "read";
    case 1: return "write";
    case 2: return "open";
    case 3: return "close";
    case 4: return "stat";
    case 5: return "fstat";
    case 6: return "lstat";
    case 7: return "poll";
    case 8: return "lseek";
    case 9: return "mmap";
    case 10: return "mprotect";
    case 11: return "munmap";
    case 12: return "brk";
    case 13: return "rt_sigaction";
    case 14: return "rt_sigprocmask";
    case 15: return "rt_sigreturn";
    case 16: return "ioctl";
    case 17: return "pread64";
    case 19: return "readv";
    case 20: return "writev";
    case 21: return "access";
    case 22: return "pipe";
    case 24: return "sched_yield";
    case 25: return "mremap";
    case 28: return "madvise";
    case 32: return "dup";
    case 33: return "dup2";
    case 292: return "dup3";
    case 34: return "pause";
    case 35: return "nanosleep";
    case 39: return "getpid";
    case 40: return "sendfile";
    case 41: return "socket";
    case 42: return "connect";
    case 43: return "accept";
    case 44: return "sendto";
    case 45: return "recvfrom";
    case 46: return "sendmsg";
    case 47: return "recvmsg";
    case 48: return "shutdown";
    case 49: return "bind";
    case 50: return "listen";
    case 51: return "getsockname";
    case 52: return "getpeername";
    case 53: return "socketpair";
    case 54: return "setsockopt";
    case 55: return "getsockopt";
    case 56: return "clone";
    case 57: return "fork";
    case 58: return "vfork";
    case 59: return "execve";
    case 60: return "exit";
    case 61: return "wait4";
    case 62: return "kill";
    case 63: return "uname";
    case 72: return "fcntl";
    case 74: return "fsync";
    case 75: return "fdatasync";
    case 77: return "ftruncate";
    case 79: return "getcwd";
    case 80: return "chdir";
    case 81: return "fchdir";
    case 82: return "rename";
    case 83: return "mkdir";
    case 84: return "rmdir";
    case 86: return "link";
    case 87: return "unlink";
    case 88: return "symlink";
    case 89: return "readlink";
    case 90: return "chmod";
    case 91: return "fchmod";
    case 95: return "umask";
    case 96: return "gettimeofday";
    case 98: return "getrusage";
    case 99: return "sysinfo";
    case 102: return "getuid";
    case 104: return "getgid";
    case 107: return "geteuid";
    case 108: return "getegid";
    case 110: return "getppid";
    case 118: return "getresuid";
    case 120: return "getresgid";
    case 125: return "capget";
    case 127: return "rt_sigpending";
    case 130: return "rt_sigsuspend";
    case 131: return "sigaltstack";
    case 137: return "statfs";
    case 138: return "fstatfs";
    case 140: return "getpriority";
    case 141: return "setpriority";
    case 142: return "sched_setparam";
    case 143: return "sched_getparam";
    case 144: return "sched_setscheduler";
    case 145: return "sched_getscheduler";
    case 157: return "prctl";
    case 158: return "arch_prctl";
    case 186: return "gettid";
    case 187: return "readahead";
    case 200: return "tkill";
    case 201: return "time";
    case 202: return "futex";
    case 204: return "sched_getaffinity";
    case 217: return "getdents64";
    case 218: return "set_tid_address";
    case 221: return "fadvise64";
    case 228: return "clock_gettime";
    case 229: return "clock_getres";
    case 230: return "clock_nanosleep";
    case 231: return "exit_group";
    case 232: return "epoll_wait";
    case 233: return "epoll_ctl";
    case 234: return "tgkill";
    case 254: return "inotify_add_watch";
    case 255: return "inotify_rm_watch";
    case 257: return "openat";
    case 258: return "mkdirat";
    case 262: return "newfstatat";
    case 263: return "unlinkat";
    case 265: return "linkat";
    case 266: return "symlinkat";
    case 267: return "readlinkat";
    case 268: return "fchmodat";
    case 269: return "faccessat";
    case 271: return "ppoll";
    case 273: return "set_robust_list";
    case 280: return "utimensat";
    case 281: return "epoll_pwait";
    case 284: return "eventfd";
    case 285: return "fallocate";
    case 288: return "accept4";
    case 290: return "eventfd2";
    case 18: return "pwrite64";
    case 73: return "flock";
    case 283: return "timerfd_create";
    case 286: return "timerfd_settime";
    case 287: return "timerfd_gettime";
    case 26: return "msync";
    case 291: return "epoll_create1";
    case 293: return "pipe2";
    case 294: return "inotify_init1";
    case 295: return "preadv";
    case 296: return "pwritev";
    case 299: return "recvmmsg";
    case 302: return "prlimit64";
    case 307: return "sendmmsg";
    case 309: return "getcpu";
    case 318: return "getrandom";
    case 319: return "memfd_create";
    case 327: return "preadv2";
    case 328: return "pwritev2";
    case 332: return "statx";
    case 334: return "rseq";
    case 434: return "pidfd_open";
    case 435: return "clone3";
    case 436: return "close_range";
    case 441: return "epoll_pwait2";
    default: return "?";
    }
}

static void lx_dispatch_body(struct registers *r);
unsigned long g_lx_dispatch_cycles;
extern uint64_t g_syscycles[512];
void linux_syscall_dispatch(struct registers *r) {
    uint32_t dlo, dhi;
    __asm__ volatile("rdtsc" : "=a"(dlo), "=d"(dhi));
    uint64_t dt0 = ((uint64_t)dhi << 32) | dlo;
    unsigned long sc_nr = (unsigned long)r->rax;
    task_kernel_enter();
    lx_dispatch_body(r);
    __asm__ volatile("rdtsc" : "=a"(dlo), "=d"(dhi));
    uint64_t dd = (((uint64_t)dhi << 32) | dlo) - dt0;
    g_lx_dispatch_cycles += dd;
    if (sc_nr < 512) g_syscycles[sc_nr] += dd;
    task_kernel_leave();
}
static long lx_fstat_fill(long a1, uint8_t *st) {
    for (int i = 0; i < LXST_SIZE; i++) st[i] = 0;
    if (a1 >= 0 && a1 <= 2) {
        *(uint32_t *)(st + LXST_O_MODE) = LX_S_IFCHR | 0620;
        *(uint64_t *)(st + LXST_O_RDEV) = 0x0501;
        *(uint64_t *)(st + LXST_O_NLINK) = 1;
        *(int64_t  *)(st + LXST_O_BLKSIZE) = 1024;
        return 0;
    } else {
        const char *fp = app_fd_path((int)a1);
        struct statx sx;
        if (!fp) {
            if (!app_fd_is_open((int)a1)) { return -(long)LX_EBADF; }
            long mfsz = app_memfd_size((int)a1);
            if (mfsz >= 0) {
                *(uint32_t *)(st + LXST_O_MODE)    = LX_S_IFREG | 0600u;
                *(uint64_t *)(st + LXST_O_NLINK)   = 1;
                *(int64_t  *)(st + LXST_O_SIZE)    = (int64_t)mfsz;
                *(int64_t  *)(st + LXST_O_BLKSIZE) = 4096;
                *(int64_t  *)(st + LXST_O_BLOCKS)  = (mfsz + 511) / 512;
                *(uint64_t *)(st + LXST_O_INO)     = 0x2000ull + (uint64_t)a1;
                *(uint64_t *)(st + LXST_O_DEV)     = LX_FAKE_DEV;
                return 0;
            }
            if (app_fd_type((int)a1) == 17) {
                *(uint32_t *)(st + LXST_O_MODE)    = LX_S_IFCHR | 0666u;
                *(uint64_t *)(st + LXST_O_NLINK)   = 1;
                *(uint64_t *)(st + LXST_O_RDEV)    = (226ull << 8) | 128ull;
                *(int64_t  *)(st + LXST_O_SIZE)    = 0;
                *(int64_t  *)(st + LXST_O_BLKSIZE) = 4096;
                *(int64_t  *)(st + LXST_O_BLOCKS)  = 0;
                *(uint64_t *)(st + LXST_O_INO)     = 0x3000ull;
                *(uint64_t *)(st + LXST_O_DEV)     = LX_FAKE_DEV;
                return 0;
            }
            {   long ptsn = app_pts_number((int)a1);
                int is_pty = app_fd_type((int)a1) == 11;
                if (is_pty) {
                    *(uint32_t *)(st + LXST_O_MODE)  = LX_S_IFCHR | 0620u;
                    *(uint64_t *)(st + LXST_O_NLINK) = 1;
                    *(uint64_t *)(st + LXST_O_RDEV)  = (ptsn >= 0)
                                                       ? ((5ull << 8) | 2ull)
                                                       : ((136ull << 8) | 0ull);
                    *(int64_t  *)(st + LXST_O_BLKSIZE) = 1024;
                    *(uint64_t *)(st + LXST_O_INO)   = 0x3000ull + (uint64_t)a1;
                    *(uint64_t *)(st + LXST_O_DEV)   = LX_FAKE_DEV;
                    return 0;
                }
            }
            *(uint32_t *)(st + LXST_O_MODE)    = 0010000u | 0600u;
            *(uint64_t *)(st + LXST_O_NLINK)   = 1;
            *(int64_t  *)(st + LXST_O_BLKSIZE) = 4096;
            *(uint64_t *)(st + LXST_O_INO)     = 0x1000ull + (uint64_t)a1;
            *(uint64_t *)(st + LXST_O_DEV)     = LX_FAKE_DEV;
            return 0;
        }
        if (vfs_stat(fp, &sx) != 0) { return -(long)LX_EBADF; }
        int isdir = (sx.stx_mode & 0170000u) == 0040000u;
        *(uint32_t *)(st + LXST_O_MODE)    = (sx.stx_mode & 07777u)
                                             ? sx.stx_mode
                                             : (isdir ? (0040000u | 0755u) : (LX_S_IFREG | 0644u));
        *(uint64_t *)(st + LXST_O_NLINK)   = sx.stx_nlink ? sx.stx_nlink : (isdir ? 2u : 1u);
        *(int64_t  *)(st + LXST_O_ATIME)   = (int64_t)sx.stx_mtime;
        *(int64_t  *)(st + LXST_O_MTIME)   = (int64_t)sx.stx_mtime;
        *(int64_t  *)(st + LXST_O_CTIME)   = (int64_t)sx.stx_mtime;
        *(int64_t  *)(st + LXST_O_SIZE)    = (int64_t)sx.stx_size;
        *(int64_t  *)(st + LXST_O_BLKSIZE) = 4096;
        *(int64_t  *)(st + LXST_O_BLOCKS)  = (int64_t)((sx.stx_size + 511) / 512);
        *(uint64_t *)(st + LXST_O_INO)     = sx.stx_ino;
        *(uint64_t *)(st + LXST_O_DEV)     = LX_FAKE_DEV;
        return 0;
    }
}

static void lx_dispatch_body(struct registers *r) {
    unsigned long ring_slot;
    lx_thread_calls_bump();
    { extern unsigned long g_syscnt[512]; if (r->rax < 512) g_syscnt[r->rax]++; }
    vmm_tlb_discharge();
    lx_syscall_count++;
    app_count_lx_syscall(r->rax);
    {
        ring_slot = __atomic_fetch_add(&g_lxring_i, 1, __ATOMIC_RELAXED);
        struct lxring_ent *re = &g_lxring[ring_slot & (LXRING_N - 1)];
        re->nr = (uint32_t)r->rax; re->tid = task_current_id(); re->pid = app_current_pid(); re->seq = ring_slot;
        re->a1 = r->rdi; re->a2 = r->rsi; re->a3 = r->rdx;
        re->ret = LX_INFLIGHT;
        re->path[0] = 0;
        int pa = lx_path_arg(re->nr);
        if (pa) {
            uint64_t up = (pa == 1) ? r->rdi : r->rsi;
            if (up && vmm_user_str_ok(up, LX_STRMAX)) {
                const char *sp = (const char *)up;
                int ci = 0;
                while (ci < (int)sizeof re->path - 1 && sp[ci]) { re->path[ci] = sp[ci]; ci++; }
                re->path[ci] = 0;
            }
        }

    }
    if (g_lx_systrace && (lx_syscall_count & 0xFFF) == 0)
        kprintf("[sys] %ld(%lx,%lx,%lx)\n", (long)r->rax, r->rdi, r->rsi, r->rdx);
    long a1 = (long)r->rdi, a3 = (long)r->rdx;
    const char *p2 = (const char *)r->rsi;

    switch (r->rax) {
    case LXS_write: {
        if (a3 > 0 && a3 < 4096 && vmm_user_ok(r->rsi, (uint64_t)a3))
            lx_trace_on_error((const char *)r->rsi, (unsigned long)a3);
        if ((a1 != 1 && a1 != 2) || app_fd_is_open((int)a1)) {
            if (a3 < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
            if (a3 && !vmm_user_ok(r->rsi, (uint64_t)a3)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            long w = app_fd_write((int)a1, (const void *)r->rsi, (unsigned long)a3);
            if (w == 0 && a3 > 0 && app_fd_type((int)a1) != 12)
                kprintf("[linuxabi] write(fd %ld, %ld bytes) made NO PROGRESS\n", a1, a3);
            if (w == 0 && a3 > 0 && app_fd_type((int)a1) == 12) w = APP_FD_EAGAIN;
            r->rax = (w < 0) ? (uint64_t)lx_fd_err(w) : (uint64_t)w;
            break;
        }
        if (a3 < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (a3 && !vmm_user_ok(r->rsi, (uint64_t)a3)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        {
            lx_emit(p2, (unsigned long)a3);
        }
        r->rax = (uint64_t)a3;
        break;
    }
    case LXS_readv:
    case LXS_preadv:
    case LXS_preadv2: {
        long noff = (r->rax == LXS_readv) ? -1 : (long)r->r10;
        const struct lx_iovec *v = (const struct lx_iovec *)r->rsi;
        if (a3 < 0 || a3 > 1024) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (!vmm_user_ok(r->rsi, (uint64_t)a3 * sizeof *v)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        if (!app_fd_is_open((int)a1) && a1 != 0) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
        long total = 0;
        for (long i = 0; i < a3; i++) {
            char *b = (char *)v[i].iov_base;
            unsigned long n = v[i].iov_len;
            if (!n) continue;
            if (!vmm_user_ok((uint64_t)v[i].iov_base, n)) { if (!total) total = -(long)LX_EFAULT; break; }
            long got;
            if (noff >= 0) {
                const char *fp = app_fd_path((int)a1);
                got = fp ? vfs_pread(fp, b, n, (uint64_t)noff + (uint64_t)total) : -1;
            } else {
                got = app_fd_read((int)a1, b, n);
            }
            if (got == APP_FD_EAGAIN) { if (!total) total = -(long)LX_EAGAIN; break; }
            if (got < 0) { if (!total) total = (long)lx_fd_err(got); break; }
            total += got;
            if ((unsigned long)got < n) break;
        }
        r->rax = (uint64_t)total;
        break;
    }
    case LXS_pwritev:
    case LXS_pwritev2:
    case LXS_writev: {
        int fd_tab = app_fd_is_open((int)a1);
        if (a1 != 1 && a1 != 2 && !fd_tab) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
        const struct lx_iovec *v = (const struct lx_iovec *)r->rsi;
        if (a3 < 0 || a3 > 1024) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (!vmm_user_ok(r->rsi, (uint64_t)a3 * sizeof *v)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        long total = 0;
        for (long i = 0; i < a3; i++) {
            const char *b = (const char *)v[i].iov_base;
            unsigned long n = v[i].iov_len;
            if (!n) continue;
            if (!b || !vmm_user_ok((uint64_t)b, n)) { r->rax = (uint64_t)-(long)LX_EFAULT; goto done; }
            if (fd_tab) {
                long w = app_fd_write((int)a1, b, n);
                if (w == 0 && app_fd_type((int)a1) == 12) w = APP_FD_EAGAIN;
                if (w < 0) {
                    if (total > 0) { r->rax = (uint64_t)total; goto done; }
                    r->rax = (uint64_t)lx_fd_err(w); goto done;
                }
                total += w;
                if ((unsigned long)w < n) { r->rax = (uint64_t)total; goto done; }
            } else {
                lx_emit(b, (unsigned long)n);
                total += (long)n;
            }
        }
        r->rax = (uint64_t)total;
        break;
    }
    done: break;
    case LXS_getpid:
        r->rax = (uint64_t)app_current_pid();
        break;
    case LXS_arch_prctl:
        if (a1 == ARCH_SET_FS) { task_set_fs_base(r->rsi); r->rax = 0; }
        else                    r->rax = (uint64_t)-(long)LX_EINVAL;
        break;
    case LXS_set_tid_address:
        r->rax = (uint64_t)app_set_tid_address(r->rdi);
        break;
    case LXS_unlink_:
        if (r->rdi && vmm_user_str_ok(r->rdi, LX_STRMAX)) {
            const char *up_ = (const char *)r->rdi;
            const char *t_ = "/dev/shm/";
            int k_ = 0; while (t_[k_] && up_[k_] == t_[k_]) k_++;
            if (!t_[k_] && up_[k_]) {
                int urc = app_shm_unlink(up_ + k_);
                r->rax = (urc < 0) ? (uint64_t)(long)urc : 0;
                break;
            }
        }
        __attribute__((fallthrough));
    case LXS_unlinkat_: {
        int is_at = (r->rax == LXS_unlinkat_);
        uint64_t up = is_at ? r->rsi : r->rdi;
        const char *upath = (const char *)up;
        if (!upath || !vmm_user_str_ok(up, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        char xp[VFS_PATH_MAX];
        const char *path = lx_xlate_at(is_at ? (long)r->rdi : LX_AT_FDCWD, upath, xp, sizeof xp);
        struct statx rsx;
        if (vfs_lstat(path, &rsx) != 0) { r->rax = (uint64_t)-(long)LX_ENOENT; break; }
        int isdir = (rsx.stx_mode & 0170000u) == 0040000u;
        int rmdir = is_at && (r->rdx & 0x200);
        if (isdir && !rmdir) { r->rax = (uint64_t)-(long)LX_EISDIR; break; }
        if (!isdir && rmdir) { r->rax = (uint64_t)-(long)LX_ENOTDIR; break; }
        if (vfs_remove(path) == 0) { r->rax = 0; break; }
        r->rax = (uint64_t)-(long)(isdir ? LX_ENOTEMPTY : LX_EIO);
        break;
    }
    case LXS_mkdir_:
    case LXS_mkdirat_: {
        int mk_at = (r->rax == LXS_mkdirat_);
        uint64_t up = mk_at ? r->rsi : r->rdi;
        const char *upath = (const char *)up;
        if (!upath || !vmm_user_str_ok(up, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        char xp[VFS_PATH_MAX];
        const char *path = lx_xlate_at(mk_at ? (long)r->rdi : LX_AT_FDCWD, upath, xp, sizeof xp);
        { int e = 0; while (xp[e]) e++;
          while (e > 1 && xp[e - 1] == '/') xp[--e] = 0;
          if (path == xp) path = xp; }
        long mk = vfs_mkdir(path);
        if (mk == -2) { r->rax = (uint64_t)-(long)LX_EEXIST; break; }
        if (mk != 0) {
            struct statx ex;
            if (vfs_stat(path, &ex) == 0) { r->rax = (uint64_t)-(long)LX_EEXIST; break; }
            char par[VFS_PATH_MAX]; int pe = 0;
            while (path[pe] && pe < (int)sizeof par - 1) { par[pe] = path[pe]; pe++; }
            par[pe] = 0;
            while (pe > 1 && par[pe - 1] != '/') pe--;
            if (pe > 1) pe--;
            par[pe] = 0;
            struct statx pst;
            int parent_there = (pe > 0 && vfs_stat(par, &pst) == 0);
            static unsigned long mkfail;
            if (++mkfail <= 8 || (mkfail % 256) == 0)
            kprintf("[linuxabi] mkdir(%s) FAILED (#%lu: %s) -- parent '%s' %s\n",
                    path, mkfail, blockdev_mount_last_error(), par,
                    parent_there ? "EXISTS, so the filesystem refused a directory it "
                                   "should have created (reporting EIO, not ENOENT)"
                                 : "is missing (ENOENT is correct; the caller should "
                                   "create it first)");
            r->rax = (uint64_t)-(long)(parent_there ? LX_EIO : LX_ENOENT);
            break;
        }
        r->rax = 0;
        break;
    }
    case LXS_link_:
    case LXS_linkat_: {
        uint64_t uo = (r->rax == LXS_link_) ? r->rdi : r->rsi;
        uint64_t un = (r->rax == LXS_link_) ? r->rsi : r->r10;
        if (!uo || !un || !vmm_user_str_ok(uo, LX_STRMAX) || !vmm_user_str_ok(un, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        char xo[VFS_PATH_MAX], xn[VFS_PATH_MAX];
        long odir = (r->rax == LXS_link_) ? LX_AT_FDCWD : (long)r->rdi;
        long ndir = (r->rax == LXS_link_) ? LX_AT_FDCWD : (long)r->rdx;
        const char *op = lx_xlate_at(odir, (const char *)uo, xo, sizeof xo);
        const char *np = lx_xlate_at(ndir, (const char *)un, xn, sizeof xn);
        r->rax = (uint64_t)(vfs_link(op, np) == 0 ? 0 : -(long)LX_EPERM);
        break;
    }
    case LXS_symlink_:
    case LXS_symlinkat_: {
        uint64_t ut = r->rdi;
        uint64_t ul = (r->rax == LXS_symlink_) ? r->rsi : r->rdx;
        if (!ut || !ul || !vmm_user_str_ok(ut, LX_STRMAX) || !vmm_user_str_ok(ul, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        char xl[VFS_PATH_MAX];
        long ldir = (r->rax == LXS_symlink_) ? LX_AT_FDCWD : (long)r->rsi;
        const char *lp = lx_xlate_at(ldir, (const char *)ul, xl, sizeof xl);
        r->rax = (uint64_t)(vfs_symlink(lp, (const char *)ut) == 0 ? 0 : -(long)LX_EPERM);
        break;
    }
    case LXS_utimensat_: {
        if (r->r10 & ~(uint64_t)(LX_AT_SYMLINK_NOFOLLOW | LX_AT_EMPTY_PATH)) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        char xu[VFS_PATH_MAX];
        const char *up2 = 0;
        int of_fd = !r->rsi;
        if (!of_fd) {
            if (!vmm_user_str_ok(r->rsi, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            if (!((const char *)r->rsi)[0]) {
                if (!(r->r10 & LX_AT_EMPTY_PATH)) { r->rax = (uint64_t)-(long)LX_ENOENT; break; }
                of_fd = 1;
            }
        }
        if (of_fd) {
            if ((long)a1 == LX_AT_FDCWD) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            if (!app_fd_is_open((int)a1)) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
            up2 = app_fd_path((int)a1);
        } else {
            up2 = lx_xlate_at((long)a1, (const char *)r->rsi, xu, sizeof xu);
        }
        long at = -1, mt = -1;
        long now = (long)lx_realtime_sec();
        if (!r->rdx) { at = now; mt = now; }
        else if (vmm_user_ok(r->rdx, 32)) {
            const int64_t *ts = (const int64_t *)r->rdx;
            int bad = 0;
            for (int k = 1; k <= 3; k += 2)
                if (ts[k] != 0x3fffffff && ts[k] != 0x3ffffffe && (ts[k] < 0 || ts[k] >= 1000000000)) bad = 1;
            if (bad) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
            at = (ts[1] == 0x3fffffff) ? now : (ts[1] == 0x3ffffffe ? -1 : (long)ts[0]);
            mt = (ts[3] == 0x3fffffff) ? now : (ts[3] == 0x3ffffffe ? -1 : (long)ts[2]);
        } else { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        if (!up2) { r->rax = 0; break; }
        r->rax = (uint64_t)(vfs_utimes(up2, at, mt) == 0 ? 0 : -(long)LX_ENOENT);
        break;
    }
    case LXS_pidfd_open_: {
        int pfd = app_pidfd_open((int)a1);
        r->rax = (pfd < 0) ? (uint64_t)-(long)LX_ESRCH : (uint64_t)pfd;
        break;
    }
    case LXS_rmdir_: {
        const char *upath = (const char *)r->rdi;
        if (!upath || !vmm_user_str_ok(r->rdi, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        char xp[VFS_PATH_MAX]; const char *path = lx_xlate(upath, xp, sizeof xp);
        struct statx dsx;
        if (vfs_lstat(path, &dsx) != 0) { r->rax = (uint64_t)-(long)LX_ENOENT; break; }
        if ((dsx.stx_mode & 0170000u) != 0040000u) { r->rax = (uint64_t)-(long)LX_ENOTDIR; break; }
        r->rax = (uint64_t)(vfs_remove(path) == 0 ? 0 : -(long)LX_ENOTEMPTY);
        break;
    }
    case LXS_fchdir_: {
        const char *fp = app_fd_path((int)a1);
        if (!fp) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
        if (vfs_chdir(fp) != 0) { r->rax = (uint64_t)-(long)LX_ENOTDIR; break; }
        app_chdir_track(fp);
        r->rax = 0;
        break;
    }
    case LXS_chdir_: {
        const char *up = (const char *)r->rdi;
        if (!up || !vmm_user_str_ok(r->rdi, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        char xp[VFS_PATH_MAX]; const char *path = lx_xlate(up, xp, sizeof xp);
        if (vfs_chdir(path) != 0) { r->rax = (uint64_t)-(long)LX_ENOENT; break; }
        app_chdir_track(path);
        r->rax = 0;
        break;
    }
    case LXS_kill_:
    case LXS_tkill_:
    case LXS_tgkill_: {
        int sig = (r->rax == LXS_tgkill_) ? (int)r->rdx : (int)r->rsi;
        if (sig < 0 || sig >= APP_NSIG_LX) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (sig == 0) { r->rax = 0; break; }
        long tpid = (r->rax == LXS_tkill_) ? 0 : a1;
        int ttid  = (r->rax == LXS_tkill_) ? (int)a1 : (int)r->rsi;
        int rc = app_raise_signal_to_thread((int)tpid, ttid, sig);
        if (rc < 0) rc = app_raise_signal_to((int)tpid, sig);
        if (rc == 1) {
            kprintf("\n[linuxabi] *** pid %d DIED of signal %d (raised at itself, no handler) ***\n",
                    app_sys_getpid(), sig);
            lx_fatal_record(app_sys_getpid(), sig);
            lx_trace_dump(sig == 6 ? "abort()" : "the fatal signal");
            lx_user_backtrace(r);
            app_note_kill_sig(sig);
            app_sys_exit(128 + sig);
            break;
        }
        r->rax = (rc < 0) ? (uint64_t)-(long)LX_ESRCH : 0;
        break;
    }
    case LXS_uname: {
        if (!vmm_user_ok(r->rdi, 6 * 65)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        char *u = (char *)r->rdi;
        for (int i = 0; i < 6 * 65; i++) u[i] = 0;
        static const char *f[6] = { "Linux", "osdev", "6.1.0",
                                    "OS-DEV (from-scratch kernel, Linux ABI layer)",
                                    "x86_64", "(none)" };
        for (int k = 0; k < 6; k++)
            for (int i = 0; f[k][i] && i < 64; i++) u[k * 65 + i] = f[k][i];
        r->rax = 0;
        break;
    }
    case LXS_statx_: {
        const char *up = (const char *)r->rsi;
        if (!up || !vmm_user_str_ok(r->rsi, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        if (!vmm_user_ok(r->r8, 256)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        struct statx sx;
        int st_rc = -1;
        if (!up[0]) {
            if (!(r->rdx & LX_AT_EMPTY_PATH)) { r->rax = (uint64_t)-(long)LX_ENOENT; break; }
            if ((long)r->rdi != LX_AT_FDCWD) {
                uint8_t tst[LXST_SIZE];
                long frc = lx_fstat_fill((long)r->rdi, tst);
                if (frc < 0) { r->rax = (uint64_t)frc; break; }
                for (unsigned i = 0; i < sizeof sx; i++) ((char *)&sx)[i] = 0;
                sx.stx_mode  = *(uint32_t *)(tst + LXST_O_MODE);
                sx.stx_nlink = (unsigned)*(uint64_t *)(tst + LXST_O_NLINK);
                sx.stx_size  = (unsigned long)*(int64_t *)(tst + LXST_O_SIZE);
                sx.stx_ino   = (unsigned)*(uint64_t *)(tst + LXST_O_INO);
                sx.stx_mtime = (unsigned long)*(int64_t *)(tst + LXST_O_MTIME);
                sx.stx_rdev  = *(uint64_t *)(tst + LXST_O_RDEV);
                st_rc = 0;
            } else up = ".";
        }
        char xp[VFS_PATH_MAX]; const char *path = lx_xlate_at((long)r->rdi, up, xp, sizeof xp);
        if (st_rc != 0)
            st_rc = (r->rdx & LX_AT_SYMLINK_NOFOLLOW) ? vfs_lstat(path, &sx) : vfs_stat(path, &sx);
        if (st_rc != 0) {
            if (g_lx_statfail < 400) {
                g_lx_statfail++;
                kprintf("[linuxabi] statx(\"%s\") -> \"%s\": no such path\n", up, path);
            }
            r->rax = (uint64_t)-(long)LX_ENOENT; break;
        }
        uint8_t *o = (uint8_t *)r->r8;
        for (int i = 0; i < 256; i++) o[i] = 0;
        int isdir = (sx.stx_mode & 0170000u) == 0040000u;
        *(uint32_t *)(o + 0)  = 0x7ff;
        *(uint32_t *)(o + 4)  = 4096;
        *(uint32_t *)(o + 16) = sx.stx_nlink ? sx.stx_nlink : (isdir ? 2u : 1u);
        *(uint16_t *)(o + 28) = (uint16_t)((sx.stx_mode & 07777u) ? sx.stx_mode
                                           : (isdir ? (0040000u | 0755u) : (0100000u | 0644u)));
        *(uint64_t *)(o + 32) = sx.stx_ino;
        *(uint64_t *)(o + 40) = sx.stx_size;
        *(uint64_t *)(o + 48) = (sx.stx_size + 511) / 512;
        if (sx.stx_rdev) {
            *(uint32_t *)(o + 128) = (uint32_t)(sx.stx_rdev >> 8);
            *(uint32_t *)(o + 132) = (uint32_t)(sx.stx_rdev & 0xff);
        }
        for (int t = 64; t <= 112; t += 16)
            *(uint64_t *)(o + t) = sx.stx_mtime;
        *(uint32_t *)(o + 136) = LX_FAKE_DEV_MAJOR;
        *(uint32_t *)(o + 140) = LX_FAKE_DEV_MINOR;
        r->rax = 0;
        break;
    }
    case LXS_socket_: {
        int dom = (int)a1;
        int sfd = app_socket(dom, (int)r->rsi);
        if (g_lx_systrace) kprintf("[sock] socket(dom %d, type %lx) -> %d\n", dom, r->rsi, sfd);
        if (sfd < 0) {
            static const char *why[] = { "", "address family not supported",
                                         "socket type not supported",
                                         "out of file descriptors",
                                         "no free TCB slot" };
            int k = -sfd; if (k < 1 || k > 4) k = 1;
            kprintf("[sock] socket(domain %d, type 0x%lx) REFUSED: %s\n", dom, r->rsi, why[k]);
            long e = (sfd == -2) ? LX_ESOCKTNOSUPPORT
                   : (sfd == -3) ? LX_EMFILE
                   : (sfd == -4) ? LX_ENOBUFS : LX_EAFNOSUPPORT;
            r->rax = (uint64_t)-e;
            break;
        }
        {
            static int n;
            if (n < 200) { n++;
                kprintf("[sock] socket(domain %d, type 0x%lx) -> fd %d\n", dom, r->rsi, sfd); }
        }
        r->rax = (uint64_t)sfd;
        break;
    }
    case LXS_bind_:
    case LXS_connect_: {
        if (!vmm_user_ok(r->rsi, 2)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        uint16_t fam = *(const uint16_t *)r->rsi;
        if (fam == 2 ) {
            if (!vmm_user_ok(r->rsi, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            const uint8_t *sa = (const uint8_t *)r->rsi;
            uint16_t port = (uint16_t)((sa[2] << 8) | sa[3]);
            uint8_t ip[4] = { sa[4], sa[5], sa[6], sa[7] };
            if (r->rax == LXS_bind_) {
                int bp = app_inet_bind((int)a1, port);
                if (bp == -2) { r->rax = (uint64_t)-(long)LX_EADDRINUSE; break; }
                r->rax = (bp < 0) ? (uint64_t)-(long)LX_EINVAL : 0;
                break;
            }
            if (port == 0) { r->rax = (uint64_t)-(long)LX_ECONNREFUSED; break; }
            __asm__ volatile("sti");
            int crc = app_connect((int)a1, ip, port);
            __asm__ volatile("cli");
            kprintf("[net] t=%lums connect -> %d.%d.%d.%d:%d = %d\n",
                    (unsigned long)timer_ms(), ip[0], ip[1], ip[2], ip[3], port, crc);
            if (g_lx_systrace || crc != 0)
                kprintf("[sock] connect(fd %ld, %u.%u.%u.%u:%u) -> %d\n",
                        a1, ip[0], ip[1], ip[2], ip[3], port, crc);
            r->rax = (crc == 0) ? 0 : (uint64_t)-(long)LX_ECONNREFUSED;
            break;
        }
        if (fam != 1 ) { r->rax = (uint64_t)-(long)LX_EAFNOSUPPORT; break; }
        if (!vmm_user_ok(r->rsi, 3)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        const char *sun = (const char *)(r->rsi + 2);
        char xp[VFS_PATH_MAX]; const char *path = lx_xlate(sun, xp, sizeof xp);
        int is_bind = (r->rax == LXS_bind_);
        int rc2 = is_bind ? app_unix_bind((int)a1, path) : app_unix_connect((int)a1, path);
        if (g_lx_systrace || rc2 != 0)
            kprintf("[sock] %s(fd %ld, %s) -> %d\n", is_bind ? "bind" : "connect", a1, path, rc2);
        r->rax = (rc2 == 0) ? 0 : (uint64_t)-(long)(is_bind ? LX_EADDRINUSE : LX_ECONNREFUSED);
        break;
    }
    case LXS_listen_: {
        if (app_fd_type((int)a1) == 10) {
            int lrc = app_inet_listen((int)a1, (int)r->rsi);
            kprintf("[net] listen(fd %ld) on AF_INET -> %d\n", a1, lrc);
            r->rax = (uint64_t)(lrc == 0 ? 0 : -(long)LX_EADDRINUSE);
            break;
        }
        int lrc = app_unix_listen((int)a1);
        if (g_lx_systrace) kprintf("[sock] listen(fd %ld) -> %d\n", a1, lrc);
        if (lrc != 0) kprintf("[linuxabi] listen(fd %ld) FAILED\n", a1);
        r->rax = (uint64_t)(lrc == 0 ? 0 : -(long)LX_EADDRINUSE);
        break;
    }
    case LXS_accept_:
    case LXS_accept4_: {
        int is4 = (r->rax == LXS_accept4_);
        if (app_fd_type((int)a1) == 15) {
            __asm__ volatile("sti");
            int af = app_inet_accept((int)a1);
            __asm__ volatile("cli");
            if (af < 0) { r->rax = (uint64_t)lx_fd_err(af); break; }
            app_fd_set_nonblock(af, (is4 && (r->r10 & 0x800)) ? 1 : 0);
            if (is4 && (r->r10 & LXO_CLOEXEC)) app_fd_set_cloexec(af, 1);
            if (r->rsi && vmm_user_ok(r->rsi, 16)) {
                uint8_t *o = (uint8_t *)r->rsi;
                for (int i = 0; i < 16; i++) o[i] = 0;
                *(uint16_t *)o = 2;
                o[4] = 127; o[7] = 1;
            }
            if (r->rdx && vmm_user_ok(r->rdx, 4)) *(uint32_t *)r->rdx = 16;
            r->rax = (uint64_t)af;
            break;
        }
        int nf = app_unix_accept((int)a1);
        if (g_lx_systrace) kprintf("[sock] accept(fd %ld) -> %d\n", a1, nf);
        if (nf < 0) { r->rax = (uint64_t)lx_fd_err(nf); break; }
        app_fd_set_nonblock(nf, (is4 && (r->r10 & 0x800)) ? 1 : 0);
        if (is4 && (r->r10 & LXO_CLOEXEC)) app_fd_set_cloexec(nf, 1);
        if (r->rdx && vmm_user_ok(r->rdx, 4)) *(uint32_t *)r->rdx = 2;
        r->rax = (uint64_t)nf;
        break;
    }
    case LXS_socketpair_: {
        if ((int)a1 != 1 ) { r->rax = (uint64_t)-(long)LX_EAFNOSUPPORT; break; }
        if (!vmm_user_ok(r->r10, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        int sv[2];
        if (app_unix_socketpair(sv) != 0) { r->rax = (uint64_t)-(long)LX_EMFILE; break; }
        int sp_ty = (int)r->rsi;
        if ((sp_ty & 0xF) == 2 ) {
            static int told;
            if (!told) { told = 1;
                kprintf("[sock] socketpair(AF_UNIX, SOCK_DGRAM): served by the stream ring, so "
                        "MESSAGE BOUNDARIES ARE NOT PRESERVED. No caller has needed them yet.\n"); }
        }
        if (sp_ty & 0x800)   { app_fd_set_nonblock(sv[0], 1); app_fd_set_nonblock(sv[1], 1); }
        if (sp_ty & 0x80000) { app_fd_set_cloexec(sv[0], 1);  app_fd_set_cloexec(sv[1], 1);  }
        ((int *)r->r10)[0] = sv[0]; ((int *)r->r10)[1] = sv[1];
        r->rax = 0;
        break;
    }
    case LXS_getsockname_: {
        int ty = app_fd_type((int)a1);
        if (ty == 15 || ty == 16) {
            if (!r->rsi || !vmm_user_ok(r->rsi, 16)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            uint8_t *o = (uint8_t *)r->rsi;
            for (int i = 0; i < 16; i++) o[i] = 0;
            long lp = app_fd_port((int)a1);
            *(uint16_t *)o = 2;
            o[2] = (uint8_t)((lp >> 8) & 0xFF); o[3] = (uint8_t)(lp & 0xFF);
            o[4] = 127; o[7] = 1;
            if (r->rdx && vmm_user_ok(r->rdx, 4)) *(uint32_t *)r->rdx = 16;
            r->rax = 0; break;
        }
        if (ty == 9 || ty == 10) {
            if (!r->rsi || !vmm_user_ok(r->rsi, 16)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            uint8_t lip[4] = {0,0,0,0}; uint16_t lport = 0;
            app_sock_localaddr((int)a1, lip, &lport);
            uint8_t *o = (uint8_t *)r->rsi;
            for (int i = 0; i < 16; i++) o[i] = 0;
            *(uint16_t *)o = 2;
            o[2] = (uint8_t)(lport >> 8); o[3] = (uint8_t)(lport & 0xFF);
            for (int i = 0; i < 4; i++) o[4 + i] = lip[i];
            if (r->rdx && vmm_user_ok(r->rdx, 4)) *(uint32_t *)r->rdx = 16;
            r->rax = 0;
            break;
        }
        if (r->rsi && vmm_user_ok(r->rsi, 2)) *(uint16_t *)r->rsi = 1 ;
        if (r->rdx && vmm_user_ok(r->rdx, 4)) *(uint32_t *)r->rdx = 2;
        r->rax = 0;
        break;
    }
    case LXS_setsockopt_: {
        int slen = (int)r->r8;
        if (r->r10 && slen > 0 && !vmm_user_ok(r->r10, (uint64_t)slen)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        int src = app_sock_setopt((int)a1, (int)r->rsi, (int)r->rdx, (const void *)r->r10, slen);
        r->rax = (src < 0) ? (uint64_t)(long)src : 0;
        break;
    }
    case LXS_getsockopt_: {
        if (!r->r8 || !vmm_user_ok(r->r8, 4)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        int room = (int)*(const uint32_t *)r->r8;
        if (room < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (!r->r10 || !vmm_user_ok(r->r10, (uint64_t)(room > 0 ? room : 4))) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        int grc = app_sock_getopt((int)a1, (int)r->rsi, (int)r->rdx, (void *)r->r10, room);
        if (grc < 0) { r->rax = (uint64_t)(long)grc; break; }
        *(uint32_t *)r->r8 = (uint32_t)grc;
        r->rax = 0;
        break;
    }
    case LXS_sendto_: {
        long slen = (long)r->rdx;
        if (slen < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (slen && !vmm_user_ok(r->rsi, (uint64_t)slen)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        if (!r->r8) {
            long w = app_fd_write((int)a1, (const void *)r->rsi, (unsigned long)slen);
            if (w < 0 && app_fd_type((int)a1) == 9) {
                static int told;
                if (!told) { told = 1;
                    kprintf("[sock] send(fd %ld, %ld bytes) on a datagram socket FAILED: "
                            "no connected peer\n", a1, slen); }
            }
            r->rax = (w < 0) ? (uint64_t)lx_fd_err(w) : (uint64_t)w;
            break;
        }
        if (!vmm_user_ok(r->r8, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        const uint8_t *sa = (const uint8_t *)r->r8;
        if (*(const uint16_t *)sa != 2 ) { r->rax = (uint64_t)-(long)LX_EAFNOSUPPORT; break; }
        uint16_t dport = (uint16_t)((sa[2] << 8) | sa[3]);
        uint8_t dip[4] = { sa[4], sa[5], sa[6], sa[7] };
        __asm__ volatile("sti");
        long sn = app_sendto((int)a1, dip, dport, (const void *)r->rsi, (int)slen);
        __asm__ volatile("cli");
        if (g_lx_systrace)
            kprintf("[sock] sendto(fd %ld, %u.%u.%u.%u:%u, %ld) -> %ld\n",
                    a1, dip[0], dip[1], dip[2], dip[3], dport, slen, sn);
        r->rax = (sn < 0) ? (uint64_t)-(long)LX_ENETUNREACH : (uint64_t)sn;
        break;
    }
    case LXS_recvfrom_: {
        long rlen = (long)r->rdx;
        if (rlen < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (rlen && !vmm_user_ok(r->rsi, (uint64_t)rlen)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        if (app_fd_type((int)a1) != 9) {
            long got = app_fd_read((int)a1, (void *)r->rsi, (unsigned long)rlen);
            r->rax = (got < 0) ? (uint64_t)lx_fd_err(got) : (uint64_t)got;
            break;
        }
        uint8_t sip[4] = {0,0,0,0}; uint16_t sp = 0;
        long gn = app_recvfrom((int)a1, (void *)r->rsi, (int)rlen, sip, &sp);
        if (gn == APP_FD_EAGAIN) { r->rax = (uint64_t)-(long)LX_EAGAIN; break; }
        if (gn < 0) { r->rax = (uint64_t)-(long)LX_EAGAIN; break; }
        if (r->r8 && r->r9 && vmm_user_ok(r->r9, 4)) {
            uint32_t cap = *(const uint32_t *)r->r9;
            if (cap >= 16 && vmm_user_ok(r->r8, 16)) {
                uint8_t *o = (uint8_t *)r->r8;
                for (int i = 0; i < 16; i++) o[i] = 0;
                *(uint16_t *)o = 2;
                o[2] = (uint8_t)(sp >> 8); o[3] = (uint8_t)(sp & 0xFF);
                for (int i = 0; i < 4; i++) o[4 + i] = sip[i];
                *(uint32_t *)r->r9 = 16;
            }
        }
        r->rax = (uint64_t)gn;
        break;
    }
    case LXS_fadvise64_:
        r->rax = 0;
        break;
    case LXS_sendfile_: {
        int ofd = (int)a1, ifd = (int)r->rsi;
        uint64_t upoff = r->rdx;
        unsigned long count = (unsigned long)r->r10;
        long off = -1;
        if (upoff) {
            if (!vmm_user_ok(upoff, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            off = *(long *)upoff;
        }
        enum { SFBUF = 4096 };
        char *sfbuf = (char *)kmalloc(SFBUF);
        if (!sfbuf) { r->rax = (uint64_t)-(long)LX_ENOMEM; break; }
        long total = 0;
        while ((unsigned long)total < count) {
            unsigned long want = count - (unsigned long)total;
            if (want > SFBUF) want = SFBUF;
            long got = (off >= 0) ? app_pread(ifd, sfbuf, want, off + total)
                                  : app_fd_read(ifd, sfbuf, want);
            if (got <= 0) { if (total == 0 && got < 0) total = got; break; }
            long put = app_fd_write(ofd, sfbuf, (unsigned long)got);
            if (put <= 0) { if (total == 0) total = put < 0 ? put : 0; break; }
            total += put;
            if (put < got) break;
        }
        kfree(sfbuf);
        if (total >= 0 && off >= 0) *(long *)upoff = off + total;
        if (total < 0)
            total = -(long)((app_fd_is_open(ifd) && app_fd_is_open(ofd)) ? LX_EIO : LX_EBADF);
        r->rax = (uint64_t)total;
        break;
    }
    case LXS_readahead_:
        r->rax = 0;
        break;
    case LXS_ftruncate_: {
        long tr = app_ftruncate((int)a1, (long)r->rsi);
        if (g_lx_systrace) kprintf("[sock] ftruncate(fd %ld, %ld) -> %ld\n", a1, (long)r->rsi, tr);
        r->rax = (uint64_t)(tr == 0 ? 0 : -(long)LX_EINVAL);
        break;
    }
    case LXS_memfd_create_: {
        const char *nm = (const char *)r->rdi;
        if (nm && !vmm_user_str_ok(r->rdi, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        int mf = app_memfd_create(nm ? nm : "memfd", 0);
        if (mf < 0) { r->rax = (uint64_t)-(long)LX_EMFILE; break; }
        if (r->rsi & 1) app_fd_set_cloexec(mf, 1);
        if (g_lx_systrace) kprintf("[sock] memfd_create(%s) -> %d\n", nm ? nm : "?", mf);
        r->rax = (uint64_t)mf;
        break;
    }
    case LXS_sendmsg_:
    case LXS_sendmmsg_: {
        int is_mm = (r->rax == LXS_sendmmsg_);
        unsigned long vlen = is_mm ? (unsigned long)r->rdx : 1;
        if (vlen > 64) vlen = 64;
        unsigned long stride = is_mm ? 64 : 56;
        if (!vlen || !vmm_user_ok(r->rsi, vlen * stride)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        long done = 0, first = -1, err = 0;
        for (unsigned long m = 0; m < vlen; m++) {
            const uint8_t *h = (const uint8_t *)(r->rsi + m * stride);
            uint64_t nameptr = *(const uint64_t *)(h + 0);
            uint32_t namelen = *(const uint32_t *)(h + 8);
            uint64_t iovptr  = *(const uint64_t *)(h + 16);
            uint64_t iovlen  = *(const uint64_t *)(h + 24);
            if (iovlen > LX_MSG_IOV) { err = -(long)LX_EMSGSIZE; break; }
            if (iovlen && !vmm_user_ok(iovptr, iovlen * sizeof(struct lx_iovec))) { err = -(long)LX_EFAULT; break; }
            uint8_t *gbuf = kmalloc(LX_MSG_STAGE);
            if (!gbuf) { err = -(long)LX_ENOMEM; break; }
            unsigned long tot = 0;
            int clamped = 0;
            int pend_fds[64]; int pend_nfd = 0;
            int is_dgram = (app_fd_type((int)a1) == 9) || (nameptr && namelen >= 8);
            const struct lx_iovec *v = (const struct lx_iovec *)iovptr;
            for (uint64_t i = 0; i < iovlen; i++) {
                unsigned long n = v[i].iov_len;
                if (!n) continue;
                if (!v[i].iov_base || !vmm_user_ok((uint64_t)v[i].iov_base, n)) { err = -(long)LX_EFAULT; break; }
                if (tot + n > LX_MSG_STAGE) {
                    if (is_dgram) { err = -(long)LX_EMSGSIZE; break; }
                    n = LX_MSG_STAGE - tot;
                    clamped = 1;
                    if (!n) break;
                }
                for (unsigned long k = 0; k < n; k++) gbuf[tot + k] = ((const uint8_t *)v[i].iov_base)[k];
                tot += n;
                if (clamped) break;
            }
            if (err) { kfree(gbuf); break; }
            uint64_t ctl = *(const uint64_t *)(h + 32);
            uint64_t ctllen = *(const uint64_t *)(h + 40);
            if (ctl && ctllen >= 16 && vmm_user_ok(ctl, ctllen)) {
                const uint8_t *cm = (const uint8_t *)ctl;
                uint64_t clen = *(const uint64_t *)(cm + 0);
                int level = *(const int *)(cm + 8), ctype = *(const int *)(cm + 12);
                if (level == 1 && ctype == 1 &&
                    clen >= 16 && clen <= ctllen) {
                    int nfd = (int)((clen - 16) / sizeof(int));
                    {   static int peak;
                        if (nfd > peak) { peak = nfd;
                            kprintf("[scm] most descriptors in one sendmsg so far: %d "
                                    "(capacity %d)\n", nfd, app_scm_capacity()); } }
                    const int *fds = (const int *)(cm + 16);
                    if (app_scm_capacity() < nfd) {
                        static int told;
                        if (told++ < 4)
                            kprintf("[sock] SCM_RIGHTS: %d descriptors will not fit (capacity %d) "
                                    "-- refusing the WHOLE message with EAGAIN rather than "
                                    "delivering some of it\n", nfd, app_scm_capacity());
                        kfree(gbuf);
                        err = -(long)LX_EAGAIN;
                        break;
                    }
                    if (nfd > (int)(sizeof pend_fds / sizeof pend_fds[0])) {
                        kfree(gbuf); err = -(long)LX_EINVAL; break;
                    }
                    for (int q = 0; q < nfd; q++) pend_fds[q] = fds[q];
                    pend_nfd = nfd;
                    {   int room = app_unix_txroom((int)a1);
                        if (room >= 0 && (unsigned long)room < tot) {
                            g_scm_held_back++;
                            kfree(gbuf);
                            err = -(long)LX_EAGAIN;
                            break;
                        }
                    }
                    {   int passed = 0;
                        for (int q = 0; q < pend_nfd; q++) {
                            if (app_unix_send_fd((int)a1, pend_fds[q]) != 0) {
                                kprintf("[sock] SCM_RIGHTS: could not pass fd %d (%d of %d done)\n",
                                        pend_fds[q], passed, pend_nfd);
                                break;
                            }
                            passed++;
                            if (g_lx_systrace) kprintf("[sock] SCM_RIGHTS: passed fd %d\n", pend_fds[q]);
                        }
                        if (passed != pend_nfd) { kfree(gbuf); err = -(long)LX_EBADF; break; }
                        pend_nfd = 0;
                    }
                }
            }
            long sn;
            if (nameptr && namelen >= 8 && vmm_user_ok(nameptr, 8)) {
                const uint8_t *sa = (const uint8_t *)nameptr;
                uint16_t dport = (uint16_t)((sa[2] << 8) | sa[3]);
                uint8_t dip[4] = { sa[4], sa[5], sa[6], sa[7] };
                sn = app_sendto((int)a1, dip, dport, gbuf, (int)tot);
                if (sn < 0) err = -(long)LX_ENETUNREACH;
            } else {
                sn = app_fd_write((int)a1, gbuf, tot);
                if (sn < 0) err = lx_fd_err(sn);
            }
            if (pend_nfd > 0) kprintf("[sock] BUG: %d descriptor(s) still pending after the write\n", pend_nfd);
            kfree(gbuf);
            if (err) break;
            if (clamped) { static int told; if (!told) { told = 1;
                kprintf("[sock] sendmsg: a message longer than %d bytes was short-written "
                        "(legal for a stream; the caller will send the rest)\n", LX_MSG_STAGE); } }
            if (first < 0) first = sn;
            if (is_mm) *(uint32_t *)(h + 56) = (uint32_t)sn;
            done++;
        }
        if (done == 0 && err) { r->rax = (uint64_t)err; break; }
        if (done == 0) { r->rax = (uint64_t)-(long)LX_EAGAIN; break; }
        r->rax = is_mm ? (uint64_t)done : (uint64_t)first;
        break;
    }
    case LXS_recvmsg_:
    case LXS_recvmmsg_: {
        int is_mm = (r->rax == LXS_recvmmsg_);
        long rflags = is_mm ? (long)r->r10 : (long)r->rdx;
        unsigned long vlen = is_mm ? (unsigned long)r->rdx : 1;
        if (vlen > 64) vlen = 64;
        unsigned long stride = is_mm ? 64 : 56;
        if (!vlen || !vmm_user_ok(r->rsi, vlen * stride)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        long done = 0, first = -1, rerr = 0;
        for (unsigned long m = 0; m < vlen; m++) {
            uint8_t *h = (uint8_t *)(r->rsi + m * stride);
            uint64_t nameptr = *(const uint64_t *)(h + 0);
            uint64_t iovptr  = *(const uint64_t *)(h + 16);
            uint64_t iovlen  = *(const uint64_t *)(h + 24);
            if (!iovlen) { rerr = -(long)LX_EINVAL; break; }
            if (iovlen > LX_MSG_IOV) { rerr = -(long)LX_EMSGSIZE; break; }
            if (!vmm_user_ok(iovptr, iovlen * sizeof(struct lx_iovec))) { rerr = -(long)LX_EFAULT; break; }
            const struct lx_iovec *v = (const struct lx_iovec *)iovptr;
            uint8_t *sbuf = kmalloc(LX_MSG_STAGE);
            if (!sbuf) { r->rax = (uint64_t)-(long)LX_ENOMEM; goto msgdone; }
            #define sbuf_free() kfree(sbuf)
            unsigned long want = 0, asked = 0;
            for (uint64_t i = 0; i < iovlen; i++) asked += v[i].iov_len;
            want = asked;
            if (want > LX_MSG_STAGE) want = LX_MSG_STAGE;
            if (!want) { sbuf_free(); rerr = -(long)LX_EINVAL; break; }
            uint8_t sip[4] = {0,0,0,0}; uint16_t sp = 0;
            long gn;
            int nb_save = app_fd_nonblock((int)a1);
            if (rflags & 0x40) app_fd_set_nonblock((int)a1, 1);
            if (app_fd_type((int)a1) == 9) gn = app_recvfrom((int)a1, sbuf, (int)want, sip, &sp);
            else                            gn = app_fd_read((int)a1, sbuf, want);
            if (rflags & 0x40) app_fd_set_nonblock((int)a1, nb_save);
            if (g_wl_verbose) kprintf("[sock] recvmsg(fd %ld) want=%lu -> %ld\n", a1, want, gn);
            if (gn == APP_FD_EAGAIN) { sbuf_free(); if (done == 0) { r->rax = (uint64_t)-(long)LX_EAGAIN; goto msgdone; } break; }
            if (gn < 0) { sbuf_free(); rerr = lx_fd_err(gn); break; }
            unsigned long off = 0;
            for (uint64_t i = 0; i < iovlen && off < (unsigned long)gn; i++) {
                unsigned long n = v[i].iov_len;
                if (!n) continue;
                if (!v[i].iov_base || !vmm_user_ok((uint64_t)v[i].iov_base, n)) break;
                if (n > (unsigned long)gn - off) n = (unsigned long)gn - off;
                for (unsigned long k = 0; k < n; k++) ((uint8_t *)v[i].iov_base)[k] = sbuf[off + k];
                off += n;
            }
            if (nameptr && vmm_user_ok(nameptr, 16)) {
                uint8_t *o = (uint8_t *)nameptr;
                for (int i = 0; i < 16; i++) o[i] = 0;
                *(uint16_t *)o = 2;
                o[2] = (uint8_t)(sp >> 8); o[3] = (uint8_t)(sp & 0xFF);
                for (int i = 0; i < 4; i++) o[4 + i] = sip[i];
                *(uint32_t *)(h + 8) = 16;
            }
            uint32_t mflags = 0;
            if (app_fd_type((int)a1) == 9 && (unsigned long)gn > asked) mflags |= 0x20;
            {
                uint64_t ctl = *(const uint64_t *)(h + 32);
                uint64_t ctllen = *(const uint64_t *)(h + 40);
                uint64_t wrote = 0;
                if (ctl && ctllen >= 16 + sizeof(int) && vmm_user_ok(ctl, ctllen)) {
                    int cap = (int)((ctllen - 16) / sizeof(int));
                    uint8_t *cm = (uint8_t *)ctl;
                    int *outfds = (int *)(cm + 16);
                    int nfd = 0;
                    while (nfd < cap) {
                        int nf2 = app_unix_recv_fd((int)a1);
                        if (nf2 < 0) break;
                        if (rflags & 0x40000000) app_fd_set_cloexec(nf2, 1);
                        outfds[nfd++] = nf2;
                        if (g_lx_systrace) kprintf("[sock] SCM_RIGHTS: received fd %d\n", nf2);
                    }
                    if (nfd == cap && app_unix_peek_fd((int)a1) >= 0) mflags |= 0x8;
                    if (nfd > 0) {
                        wrote = 16 + (uint64_t)nfd * sizeof(int);
                        *(uint64_t *)(cm + 0) = wrote;
                        *(int *)(cm + 8)  = 1;
                        *(int *)(cm + 12) = 1;
                    }
                }
                *(uint64_t *)(h + 40) = wrote;
            }
            *(uint32_t *)(h + 48) = mflags;
            sbuf_free();
            if (first < 0) first = (long)off;
            if (is_mm) *(uint32_t *)(h + 56) = (uint32_t)off;
            done++;
        }
        #undef sbuf_free
        if (done == 0 && rerr) { r->rax = (uint64_t)rerr; break; }
        if (done == 0) { r->rax = (uint64_t)-(long)LX_EAGAIN; break; }
        r->rax = is_mm ? (uint64_t)done : (uint64_t)first;
        msgdone: break;
    }
    case LXS_nanosleep_:
        r->rdx = r->rdi; r->r10 = r->rsi; a1 = 0; r->rsi = 0;
    case LXS_clock_nanosleep_: {
        if (!r->rdx || !vmm_user_ok(r->rdx, 16)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        const uint64_t *ts = (const uint64_t *)r->rdx;
        uint64_t ms = ts[0] * 1000ull + (ts[1] + 999999ull) / 1000000ull;
        if (r->rsi & 1) {
            int64_t now = (a1 == 0 )
                ? (int64_t)lx_realtime_sec() * 1000 + (int64_t)(timer_ms() % 1000)
                : (int64_t)timer_ms();
            int64_t rel = (int64_t)ms - now;
            ms = (rel > 0) ? (uint64_t)rel : 0;
        }
        if (ms > 60000) ms = 60000;
        __asm__ volatile("sti");
        task_sleep_ms((int)ms);
        __asm__ volatile("cli");
        if (r->r10 && vmm_user_ok(r->r10, 16)) { ((uint64_t *)r->r10)[0] = 0; ((uint64_t *)r->r10)[1] = 0; }
        r->rax = 0;
        break;
    }
    case LXS_shutdown_: {
        int sr = (app_fd_type((int)a1) == 12) ? app_unix_shutdown((int)a1, (int)r->rsi) : 0;
        if (g_lx_systrace) kprintf("[sock] shutdown(fd %ld, how %ld) -> %d\n", a1, (long)r->rsi, sr);
        r->rax = (sr == 0) ? 0 : (uint64_t)-(long)LX_ENOTCONN;
        break;
    }
    case LXS_capget_:
        if (r->rsi && vmm_user_ok(r->rsi, 12)) {
            uint8_t *d = (uint8_t *)r->rsi;
            for (int i = 0; i < 12; i++) d[i] = 0;
        }
        r->rax = 0;
        break;
    case LXS_sched_getaffinity_: {
        long sz = (long)r->rsi;
        if (sz < 8) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (!vmm_user_ok(r->rdx, (uint64_t)sz)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        uint8_t *m = (uint8_t *)r->rdx;
        for (long i = 0; i < sz; i++) m[i] = 0;
        for (int c = 0; c < smp_cpu_count && c < sz * 8; c++) m[c / 8] |= (uint8_t)(1u << (c % 8));
        r->rax = (uint64_t)sz;
        break;
    }
    case LXS_getpriority_:
        r->rax = 20;
        break;
    case LXS_setpriority_:
        r->rax = 0;
        break;
    case LXS_sched_getparam_:
        if (r->rsi) {
            if (!vmm_user_ok(r->rsi, 4)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            *(int32_t *)r->rsi = 0;
        }
        r->rax = 0;
        break;
    case LXS_sched_getscheduler_:
        r->rax = 0;
        break;
    case LXS_sched_setparam_:
    case LXS_sched_setscheduler_:
        r->rax = 0;
        break;
    case LXS_prctl_:
        if (a1 == 15 && r->rsi && vmm_user_str_ok(r->rsi, LX_STRMAX))
            task_set_name((const char *)r->rsi);
        r->rax = 0;
        break;
    case LXS_clock_getres_: {
        if (!r->rsi) { r->rax = 0; break; }
        if (!vmm_user_ok(r->rsi, 16)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        int64_t *ts = (int64_t *)r->rsi;
        ts[0] = 0; ts[1] = (int64_t)timer_res_ns();
        r->rax = 0;
        break;
    }
    case LXS_eventfd_:
    case LXS_eventfd2_: {
        long lf = (r->rax == LXS_eventfd2_) ? (long)r->rsi : 0;
        int nf = 0;
        if (lf & 1)       nf |= EFD_SEMAPHORE;
        if (lf & 0x800)   nf |= EFD_NONBLOCK;
        if (lf & 0x80000) nf |= EFD_CLOEXEC;
        int efd = app_eventfd_create((unsigned)r->rdi, nf);
        r->rax = (efd < 0) ? (uint64_t)-(long)LX_EMFILE : (uint64_t)efd;
        break;
    }
    case LXS_timerfd_create_: {
        if (!(a1 == 0 || a1 == 1 || a1 == 7 || a1 == 8 || a1 == 9) || (r->rsi & ~(uint64_t)0x80800)) {
            r->rax = (uint64_t)-(long)LX_EINVAL; break;
        }
        int tfd = app_timerfd_create();
        if (tfd < 0) { r->rax = (uint64_t)-(long)LX_EMFILE; break; }
        app_timerfd_set_realtime(tfd, a1 == 0 || a1 == 8);
        if (r->rsi & 0x800)   app_fd_set_nonblock(tfd, 1);
        if (r->rsi & 0x80000) app_fd_set_cloexec(tfd, 1);
        r->rax = (uint64_t)tfd;
        break;
    }
    case LXS_timerfd_settime_: {
        if (!r->rdx) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        if (!vmm_user_ok(r->rdx, 32)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        const int64_t *it = (const int64_t *)r->rdx;
        if (it[0] < 0 || it[2] < 0 || it[1] < 0 || it[1] >= 1000000000 || it[3] < 0 || it[3] >= 1000000000) {
            r->rax = (uint64_t)-(long)LX_EINVAL; break;
        }
        if ((r->rsi & ~(uint64_t)3) != 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        int64_t isec = it[0] > 1000000000ll ? 1000000000ll : it[0];
        int64_t vsec = it[2] > 1000000000ll ? 1000000000ll : it[2];
        int64_t ival = isec * 1000 + (it[1] + 999999) / 1000000;
        int64_t want = vsec * 1000 + (it[3] + 999999) / 1000000;
        int64_t delay = want;
        if ((it[2] || it[3]) && (r->rsi & 1)) {
            int64_t now = app_timerfd_is_realtime((int)a1)
                ? (int64_t)lx_realtime_sec() * 1000 + (int64_t)(timer_ms() % 1000)
                : (int64_t)timer_ms();
            delay = want - now;
            if (delay <= 0) delay = 1;
        }
        if (!it[2] && !it[3]) delay = 0;
        if (r->r10) {
            if (!vmm_user_ok(r->r10, 32)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            int64_t *ov = (int64_t *)r->r10;
            long rem = app_timerfd_remaining_ms((int)a1), iv = app_timerfd_interval_ms((int)a1);
            ov[0] = iv / 1000; ov[1] = (iv % 1000) * 1000000;
            ov[2] = rem / 1000; ov[3] = (rem % 1000) * 1000000;
        }
        long rc3 = app_timerfd_settime((int)a1, (long)delay, (long)ival);
        r->rax = (rc3 < 0) ? (uint64_t)-(long)LX_EINVAL : 0;
        break;
    }
    case LXS_timerfd_gettime_: {
        if (!vmm_user_ok(r->rsi, 32)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        long rem = app_timerfd_remaining_ms((int)a1), iv = app_timerfd_interval_ms((int)a1);
        if (rem < 0) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
        int64_t *ov = (int64_t *)r->rsi;
        ov[0] = iv / 1000; ov[1] = (iv % 1000) * 1000000;
        ov[2] = rem / 1000; ov[3] = (rem % 1000) * 1000000;
        r->rax = 0;
        break;
    }
    case LXS_msync_:
        r->rax = (uint64_t)(app_msync(r->rdi, r->rsi) < 0 ? -(long)LX_EINVAL : 0);
        break;
    case LXS_epoll_create1_: {
        int efd = app_epoll_create();
        if (efd >= 0 && (a1 & LXO_CLOEXEC)) app_fd_set_cloexec(efd, 1);
        r->rax = (efd < 0) ? (uint64_t)-(long)LX_EMFILE : (uint64_t)efd;
        break;
    }
    case LXS_epoll_ctl_: {
        unsigned ev = 0; unsigned long data = 0;
        if (r->r10) {
            if (!vmm_user_ok(r->r10, 12)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            const uint8_t *p = (const uint8_t *)r->r10;
            ev   = *(const uint32_t *)(p + 0);
            data = *(const uint64_t *)(p + 4);
        }
        int rc2 = app_epoll_ctl((int)a1, (int)r->rsi, (int)r->rdx, ev, data);
        r->rax = (uint64_t)(long)rc2;
        break;
    }
    case LXS_sched_yield_:
        task_yield();
        r->rax = 0;
        break;
    case LXS_epoll_pwait2_:
    case LXS_epoll_wait_:
    case LXS_epoll_pwait_: {
        long maxev = (long)r->rdx, timeout = (long)r->r10;
        if (r->rax == LXS_epoll_pwait2_) {
            if (!r->r10) timeout = -1;
            else if (vmm_user_ok(r->r10, 16)) {
                const uint64_t *ts2 = (const uint64_t *)r->r10;
                timeout = (long)(ts2[0] * 1000ull + ts2[1] / 1000000ull);
            } else { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        }
        if (maxev <= 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (maxev > 64) maxev = 64;
        if (!vmm_user_ok(r->rsi, (uint64_t)maxev * 12)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        struct epoll_event tmp[64];
        uint64_t start = timer_ms();
        if (g_net_trace) {
            static unsigned long same; static long lastk = -1; static int told;
            if (lastk > 0 && lastk == g_epoll_lastk) same++; else same = 0;
            lastk = g_epoll_lastk;
            if (same == 400 && !told) {
                told = 1;
                kprintf("[nettrace] epoll fd %ld has answered %ld the same way 400 times "
                        "-- this loop is spinning. Its fds:\n", a1, lastk);
                app_epoll_dump((int)a1);
            }
        }
        long k = 0;
        __asm__ volatile("sti");
        int etold = 0, espins = 0;
        for (;;) {
            k = app_epoll_check((int)a1, tmp, (int)maxev);
            if (k != 0) break;
            if (timeout >= 0 && (long)(timer_ms() - start) >= timeout) break;
            espins++;
            if (g_poll_trace && !etold && (long)(timer_ms() - start) > 3000 &&
                poll_report_ok()) {
                etold = 1; g_poll_reports++;
                kprintf("[poll] pid %d tid %d STALLED in epoll_wait(%d), timeout %ld:\n",
                        app_current_pid(), task_current_id(), (int)a1, timeout);
                app_epoll_dump((int)a1);
            }
            { int nms = lx_poll_nap(espins); if (nms) lx_poll_nap_sleep(nms); }
        }
        __asm__ volatile("cli");
        if (k < 0) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
        uint8_t *out = (uint8_t *)r->rsi;
        for (long i = 0; i < k; i++) {
            *(uint32_t *)(out + i * 12 + 0) = tmp[i].events;
            *(uint64_t *)(out + i * 12 + 4) = tmp[i].data;
        }
        g_epoll_lastk = k;
        r->rax = (uint64_t)k;
        break;
    }
    case LXS_poll_:
    case LXS_ppoll_: {
        long nfds = (long)r->rsi;
        if (nfds > LX_POLL_NFDS_MAX) g_poll_nfds_refused++;
        if (nfds > g_poll_nfds_high) g_poll_nfds_high = nfds;
        if (nfds < 0 || nfds > LX_POLL_NFDS_MAX) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (nfds && !vmm_user_ok(r->rdi, (uint64_t)nfds * 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        long timeout;
        if (r->rax == LXS_poll_) timeout = (long)r->rdx;
        else if (!r->rdx) timeout = -1;
        else {
            if (!vmm_user_ok(r->rdx, 16)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            const int64_t *ts = (const int64_t *)r->rdx;
            timeout = (long)(ts[0] * 1000 + ts[1] / 1000000);
        }
        uint8_t *fds = (uint8_t *)r->rdi;
        uint64_t start = timer_ms();
        long ready = 0;
        int told = 0, spins = 0;
        __asm__ volatile("sti");
        for (;;) {
            ready = 0;
            for (long i = 0; i < nfds; i++) {
                int fd = *(const int32_t *)(fds + i * 8);
                short want = *(const int16_t *)(fds + i * 8 + 4);
                int re = (fd < 0) ? 0 : app_fd_ready(app_current(), fd, want);
                *(int16_t *)(fds + i * 8 + 6) = (short)re;
                if (re) ready++;
            }
            if (ready) break;
            if (timeout >= 0 && (long)(timer_ms() - start) >= timeout) break;
            spins++;
            if (g_poll_trace && !told && (long)(timer_ms() - start) > 3000 &&
                poll_report_ok()) {
                told = 1; g_poll_reports++;
                kprintf("[poll] pid %d tid %d STALLED on %ld fd(s), timeout %ld:\n",
                        app_current_pid(), task_current_id(), nfds, timeout);
                for (long i = 0; i < nfds; i++) {
                    int fd = *(const int32_t *)(fds + i * 8);
                    short want = *(const int16_t *)(fds + i * 8 + 4);
                    int fty = fd < 0 ? -1 : app_fd_type(fd);
                    kprintf("[poll]   fd %d type %d want %x -> %x\n", fd, fty,
                            (unsigned)(want & 0xffff),
                            fd < 0 ? 0 : app_fd_ready(app_current(), fd, want));
                    if (fty == 1) {
                        int ro = 0, wo = 0, q = 0, hw = 0;
                        pipe_state(app_fd_obj(fd), &ro, &wo, &q, &hw);
                        kprintf("[poll]     pipe #%d: %d reader(s), %d writer(s), %d byte(s) queued, had_writer=%d\n",
                                app_fd_obj(fd), ro, wo, q, hw);
                    }
                }
            }
            { int nms = lx_poll_nap(spins); if (nms) lx_poll_nap_sleep(nms); }
        }
        __asm__ volatile("cli");
        r->rax = (uint64_t)ready;
        break;
    }
    case LXS_mremap_: {
        uint64_t nb = app_mremap(r->rdi, r->rsi, r->rdx, (int)r->r10);
        r->rax = (nb == (uint64_t)-1) ? (uint64_t)-(long)LX_ENOMEM : nb;
        break;
    }
    case LXS_madvise_:
        r->rax = (uint64_t)(app_madvise(r->rdi, r->rsi, (int)r->rdx) < 0 ? -(long)LX_EINVAL : 0);
        break;
    case LXS_gettid_:
        r->rax = (uint64_t)app_gettid();
        break;
    case LXS_futex_: {
        int op = (int)r->rsi & 0x7F;
        int val = (int)r->rdx;
        if (!vmm_user_ok(r->rdi, 4)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        if (op == 0 || op == 9 ) {
            if (*(volatile int *)r->rdi != val) { r->rax = (uint64_t)-(long)LX_EAGAIN; break; }
            long ms = -1;
            if (r->r10) {
                if (!vmm_user_ok(r->r10, 16)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
                const int64_t *ts = (const int64_t *)r->r10;
                int64_t want = ts[0] * 1000 + (ts[1] + 999999) / 1000000;
                if (op == 9) {
                    int64_t now = ((int)r->rsi & 256)
                        ? (int64_t)lx_realtime_sec() * 1000 + (int64_t)(timer_ms() % 1000)
                        : (int64_t)timer_ms();
                    want -= now;
                }
                ms = (long)want;
                if (ms < 0) ms = 0;
            }
            long fr = app_futex(r->rdi, FUTEX_WAIT, val, ms);
            r->rax = (fr == 0) ? 0 : (uint64_t)-(long)(ms >= 0 ? LX_ETIMEDOUT : LX_EAGAIN);
            break;
        }
        if (op == 1 || op == 10 ) {
            long woke = app_futex(r->rdi, FUTEX_WAKE, val, -1);
            r->rax = (woke < 0) ? 0 : (uint64_t)woke;
            break;
        }
        r->rax = (uint64_t)-(long)LX_ENOSYS;
        break;
    }
    case LXS_rt_sigaction: {
        int sig = (int)a1;
        if (sig <= 0 || sig >= APP_NSIG_LX) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (sig == 9 || sig == 19) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (r->rdx) {
            if (!vmm_user_ok(r->rdx, 32)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            uint64_t *o = (uint64_t *)r->rdx;
            o[0] = app_sig_handler_of(sig);
            o[1] = (uint64_t)app_sig_flags_of(sig);
            o[2] = app_sig_restorer_of();
            o[3] = lx_sigset_out(app_sig_mask_of(sig));
        }
        if (r->rsi) {
            if (!vmm_user_ok(r->rsi, 32)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            const uint64_t *na = (const uint64_t *)r->rsi;
            app_sigaction_full(sig, na[0], na[2], (uint32_t)na[1], lx_sigset_in(na[3]));
        }
        r->rax = 0;
        break;
    }
    case LXS_rt_sigpending_:
        if (!r->rdi || !vmm_user_ok(r->rdi, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        *(uint64_t *)r->rdi = lx_sigset_out(app_sigpending());
        r->rax = 0;
        break;
    case LXS_pause_:
        __asm__ volatile("sti");
        app_pause(r);
        __asm__ volatile("cli");
        r->rax = (uint64_t)-(long)LX_EINTR;
        break;
    case LXS_rt_sigsuspend_: {
        if (!r->rdi || !vmm_user_ok(r->rdi, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        uint64_t m = lx_sigset_in(*(const uint64_t *)r->rdi);
        __asm__ volatile("sti");
        app_sigsuspend(r, m);
        __asm__ volatile("cli");
        r->rax = (uint64_t)-(long)LX_EINTR;
        break;
    }
    case LXS_rt_sigreturn_:
        app_sigreturn(r);
        break;
    case LXS_rt_sigprocmask: {
        long how = a1;
        if (r->rdx) {
            if (!vmm_user_ok(r->rdx, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            *(uint64_t *)r->rdx = lx_sigset_out(app_sigprocmask(3 , 0));
        }
        if (r->rsi) {
            if (!vmm_user_ok(r->rsi, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            if (how != 0 && how != 1 && how != 2) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
            app_sigprocmask((int)how, lx_sigset_in(*(const uint64_t *)r->rsi));
        }
        r->rax = 0;
        break;
    }
    case LXS_ioctl: {
        long req = (long)r->rsi;
        int cols = 0, rows = 0;
        {
            static struct { long fd, rq; } seen[24]; static int nseen;
            int known = 0;
            for (int i = 0; i < nseen; i++) if (seen[i].fd == a1 && seen[i].rq == req) { known = 1; break; }
            if (!known && nseen < 24) {
                seen[nseen].fd = a1; seen[nseen].rq = req; nseen++;
                if (g_lx_systrace)
                    kprintf("[linuxabi] ioctl(fd %ld, 0x%lx) type=%d\n", a1, req, app_fd_type((int)a1));
            }
        }
        if (app_fd_type((int)a1) == 17) {
            r->rax = (uint64_t)drm_ioctl((int)a1, (unsigned long)req, (void *)(uintptr_t)r->rdx);
            break;
        }

        if (req == 0x541b ) {
            if (!app_fd_is_open((int)a1) && !(a1 >= 0 && a1 <= 2)) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
            if (!vmm_user_ok(r->rdx, 4)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            long nr = 0;
            if (!app_fd_is_open((int)a1)) {
                int cc = 0, rr = 0;
                if (!app_console_size(&cc, &rr)) { r->rax = (uint64_t)-(long)LX_ENOTTY; break; }
                nr = app_console_nread();
            } else {
                int nrc = app_fd_nread((int)a1, &nr);
                if (nrc != 0) {
                    r->rax = (uint64_t)-(long)(nrc == APP_NREAD_EINVAL ? LX_EINVAL : LX_ENOTTY);
                    break;
                }
            }
            if (nr > 0x7fffffffL) nr = 0x7fffffffL;
            *(int32_t *)r->rdx = (int32_t)nr;
            r->rax = 0; break;
        }
        if (req == 0x5421 ) {
            if (!app_fd_is_open((int)a1)) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
            if (!vmm_user_ok(r->rdx, 4)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            int on = *(const int32_t *)r->rdx ? 1 : 0;
            r->rax = (app_fd_set_nonblock((int)a1, on) == 0) ? 0 : (uint64_t)-(long)LX_EBADF;
            break;
        }
        if (req == 0x5451 || req == 0x5450 ) {
            if (!app_fd_is_open((int)a1)) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
            r->rax = (app_fd_set_cloexec((int)a1, req == 0x5451) == 0) ? 0 : (uint64_t)-(long)LX_EBADF;
            break;
        }
        {   int pty_id = (app_fd_type((int)a1) == 11) ? app_fd_obj((int)a1) : -1;
            if (pty_id >= 0) {
                if (req == 0x5413 ) {
                    if (!vmm_user_ok(r->rdx, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
                    int ws = pty_ctl(pty_id, 3, 0);
                    uint16_t *w = (uint16_t *)r->rdx;
                    uint16_t pr = (uint16_t)((ws >> 16) & 0xFFFF), pc = (uint16_t)(ws & 0xFFFF);
                    if (!pr || !pc) { pr = 24; pc = 80; }
                    w[0] = pr; w[1] = pc; w[2] = (uint16_t)(pc * 8); w[3] = (uint16_t)(pr * 16);
                    r->rax = 0; break;
                }
                if (req == 0x5414 ) {
                    if (!vmm_user_ok(r->rdx, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
                    const uint16_t *w = (const uint16_t *)r->rdx;
                    pty_ctl(pty_id, 2, (int)(((unsigned)w[0] << 16) | w[1]));
                    r->rax = 0; break;
                }
                if (req == 0x5401 || req == 0x802c542a ) {
                    if (!vmm_user_ok(r->rdx, 44)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
                    uint8_t *t = (uint8_t *)r->rdx;
                    for (int i = 0; i < 44; i++) t[i] = 0;
                    int lf = pty_ctl(pty_id, 4, 0);
                    if (lf < 0) lf = ISIG | ICANON | ECHO;
                    *(uint32_t *)(t + 0)  = 0x0500u;
                    *(uint32_t *)(t + 4)  = 0x0005u;
                    *(uint32_t *)(t + 8)  = 0x00000cbfu;
                    *(uint32_t *)(t + 12) = (uint32_t)lf | 0x00008010u;
                    t[17 + 0] = 3;
                    t[17 + 1] = 28;
                    t[17 + 2] = 127;
                    t[17 + 3] = 21;
                    t[17 + 4] = 4;
                    r->rax = 0; break;
                }
                if (req == 0x5402 || req == 0x5403 || req == 0x5404 ||
                    req == 0x402c542b || req == 0x402c542c || req == 0x402c542d) {
                    if (!vmm_user_ok(r->rdx, 36)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
                    const uint8_t *t = (const uint8_t *)r->rdx;
                    unsigned lf = *(const uint32_t *)(t + 12);
                    pty_ctl(pty_id, 0, (int)(lf & (unsigned)(ISIG | ICANON | ECHO)));
                    r->rax = 0; break;
                }
                if (req == 0x540F ) {
                    if (r->rdx && vmm_user_ok(r->rdx, 4)) *(int32_t *)r->rdx = app_current_pid();
                    r->rax = 0; break;
                }
                if (req == 0x5410 ) {
                    if (r->rdx && vmm_user_ok(r->rdx, 4)) pty_ctl(pty_id, 1, (int)*(const int32_t *)r->rdx);
                    r->rax = 0; break;
                }
                if (req == 0x80045430 ) {
                    if (!vmm_user_ok(r->rdx, 4)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
                    long n = app_pts_number((int)a1);
                    if (n < 0) { r->rax = (uint64_t)-(long)LX_ENOTTY; break; }
                    *(uint32_t *)r->rdx = (uint32_t)n;
                    { static int told; if (!told) { told = 1;
                        kprintf("[tty] TIOCGPTN: fd %d is the master of /dev/pts/%ld -- openpty() "
                                "can complete now (M2206/M2211)\n", (int)a1, n); } }
                    r->rax = 0; break;
                }
                if (req == 0x40045431 ) { r->rax = 0; break; }
                r->rax = (uint64_t)-(long)LX_ENOTTY; break;
            }
        }
        int is_console = (app_fd_type((int)a1) == 14 ||
                          ((a1 >= 0 && a1 <= 2) && !app_fd_is_open((int)a1)))
                         && app_console_size(&cols, &rows);
        if (!is_console) { r->rax = (uint64_t)-(long)LX_ENOTTY; break; }
        if (req == 0x802c542a || req == 0x5401 ) {
            int sz = (req == 0x5401) ? 36 : 44;
            if (!vmm_user_ok(r->rdx, (uint64_t)sz)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            uint8_t *t = (uint8_t *)r->rdx;
            for (int i = 0; i < sz; i++) t[i] = 0;
            uint32_t ifl = 0, ofl = 0, cfl = 0, lfl = 0; uint8_t cc[19];
            if (app_termios_get(&ifl, &ofl, &cfl, &lfl, cc) != 0) { r->rax = (uint64_t)-(long)LX_ENOTTY; break; }
            *(uint32_t *)(t + 0) = ifl; *(uint32_t *)(t + 4) = ofl;
            *(uint32_t *)(t + 8) = cfl; *(uint32_t *)(t + 12) = lfl;
            for (int i = 0; i < 19; i++) t[17 + i] = cc[i];
            if (sz == 44) { *(uint32_t *)(t + 36) = 38400; *(uint32_t *)(t + 40) = 38400; }
            r->rax = 0; break;
        }
        if (req == 0x402c542b || req == 0x402c542c || req == 0x402c542d ||
            req == 0x5402 || req == 0x5403 || req == 0x5404) {
            if (!vmm_user_ok(r->rdx, 36)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            const uint8_t *t = (const uint8_t *)r->rdx;
            app_termios_set(*(const uint32_t *)(t + 0), *(const uint32_t *)(t + 4),
                            *(const uint32_t *)(t + 8), *(const uint32_t *)(t + 12), t + 17);
            r->rax = 0; break;
        }
        if (req == 0x5413 ) {
            if (!vmm_user_ok(r->rdx, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            uint16_t *w = (uint16_t *)r->rdx;
            { static int told; if (!told) { told = 1;
                kprintf("[tty] reporting a %dx%d terminal (cols x rows)\n", cols, rows); } }
            w[0] = (uint16_t)rows; w[1] = (uint16_t)cols;
            w[2] = (uint16_t)(cols * 8); w[3] = (uint16_t)(rows * 16);
            r->rax = 0; break;
        }
        if (req == 0x540F ) {
            if (r->rdx && vmm_user_ok(r->rdx, 4)) *(int32_t *)r->rdx = app_current_pid();
            r->rax = 0; break;
        }
        if (req == 0x5410 ) { r->rax = 0; break; }
        r->rax = (uint64_t)-(long)LX_ENOTTY;
        break;
    }
    case LXS_brk: {
        uint64_t cur = app_sbrk(0);
        if (a1 == 0) { r->rax = cur; break; }
        if ((uint64_t)a1 > cur) {
            uint64_t want = (uint64_t)a1 - cur;
            if (app_sbrk((long)want) == (uint64_t)-1) { r->rax = cur; break; }
            r->rax = app_sbrk(0);
            break;
        }
        {
            uint64_t lo = (uint64_t)a1;
            uint64_t base = app_heap_base();
            if (lo < base) lo = base;
            app_set_break(lo);
            r->rax = app_sbrk(0);
        }
        break;
    }
    case LXS_mmap: {
        long len = (long)r->rsi, prot = (long)r->rdx, flags = (long)r->r10;
        int fd = (int)r->r8;
        if (len <= 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (!(flags & LX_MAP_ANONYMOUS)) {
            int ty = (fd >= 0) ? app_fd_type(fd) : -1;
            if ((ty == 17 || ty == 3) && (flags & (LX_MAP_FIXED | 0x100000))) {
                r->rax = (uint64_t)-(long)LX_EINVAL; break;
            }
            if (fd >= 0 && app_fd_type(fd) == 17) {
                uint64_t db = app_mmap_drm(fd, (uint64_t)len, (uint64_t)r->r9);
                if (g_lx_systrace)
                    kprintf("[lxmmap] drm fd=%d len=%lx off=%lx -> %lx\n",
                            fd, (unsigned long)len, (unsigned long)r->r9, (unsigned long)db);
                if (!db) { r->rax = (uint64_t)-(long)LX_ENOMEM; break; }
                r->rax = db; break;
            }
            if (fd >= 0 && app_fd_type(fd) == 3) {
                int priv = !(flags & LX_MAP_SHARED);
                if (!priv && (prot & 2) && (app_memfd_seal(fd, 0) & 8)) { r->rax = (uint64_t)-(long)LX_EPERM; break; }
                uint64_t mb = app_mmap_memfd_ex(fd, (uint64_t)len, (uint64_t)r->r9, (int)prot, priv);
                if (g_lx_systrace)
                    kprintf("[lxmmap] memfd fd=%d len=%lx off=%lx -> %lx\n",
                            fd, (unsigned long)len, (unsigned long)r->r9, (unsigned long)mb);
                if (!mb) { r->rax = (uint64_t)-(long)LX_ENOMEM; break; }
                r->rax = mb; break;
            }
            const char *fpath = (fd >= 0) ? app_fd_path(fd) : 0;
            if (!fpath) { r->rax = (uint64_t)-(long)LX_ENODEV; break; }
            uint64_t fbase = app_mmap_file_at(fpath, (flags & LX_MAP_FIXED) ? r->rdi : 0,
                                              (uint64_t)len, (uint64_t)r->r9,
                                              (flags & LX_MAP_SHARED) ? 1 : 0);
            if (g_lx_mmap_trace)
                kprintf("[lxmmap] file addr=%lx len=%lx off=%lx prot=%ld fixed=%d -> %lx\n",
                        (unsigned long)r->rdi, (unsigned long)len, (unsigned long)r->r9,
                        prot, (flags & LX_MAP_FIXED) ? 1 : 0, (unsigned long)fbase);
            if (!fbase) {
                kprintf("[linuxabi] mmap(%s, len=%ld, off=%ld, fixed=%d) FAILED\n",
                        fpath, len, (long)r->r9, (flags & LX_MAP_FIXED) ? 1 : 0);
                r->rax = (uint64_t)-(long)LX_ENOMEM; break;
            }
            app_mprotect(fbase, (uint64_t)len, (int)prot);
            { extern void app_protnote_mmap(uint64_t start, uint64_t len, int prot);
              app_protnote_mmap(fbase, (uint64_t)len, (int)prot); }
        { extern void app_mmap_postcheck(uint64_t b, uint64_t l, int p, const char *how);
          app_mmap_postcheck(fbase, (uint64_t)len, (int)prot, "file"); }
            r->rax = fbase;
            break;
        }
        if (fd >= 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        uint64_t base;
        if (flags & LX_MAP_FIXED) base = app_mmap_fixed(r->rdi, (uint64_t)len);
        else {
            base = 0;
            if (r->rdi && !(r->rdi & (PAGE_SIZE - 1)))
                base = app_mmap_hint(r->rdi, (uint64_t)len);
            if (!base) base = app_mmap((uint64_t)len);
        }
        if (len >= (1L << 30))
            kprintf("[lxmmap] BIG anon request: addr=%lx len=%lx (%ld MiB) prot=%ld flags=%lx -> %lx\n",
                    (unsigned long)r->rdi, (unsigned long)len, len >> 20, prot,
                    (unsigned long)flags, (unsigned long)base);
        if (g_lx_mmap_trace)
            kprintf("[lxmmap] anon addr=%lx len=%lx prot=%ld fixed=%d -> %lx\n",
                    (unsigned long)r->rdi, (unsigned long)len, prot,
                    (flags & LX_MAP_FIXED) ? 1 : 0, (unsigned long)base);
        if (!base) {
            kprintf("[linuxabi] mmap(anon, addr=%lx, len=%lx, fixed=%d) REFUSED\n",
                    (unsigned long)r->rdi, (unsigned long)len,
                    (flags & LX_MAP_FIXED) ? 1 : 0);
            r->rax = (uint64_t)-(long)LX_ENOMEM; break;
        }
        app_mprotect(base, (uint64_t)len, (int)prot);
        { extern void app_protnote_mmap(uint64_t start, uint64_t len, int prot);
          app_protnote_mmap(base, (uint64_t)len, (int)prot); }
        { extern void app_mmap_postcheck(uint64_t b, uint64_t l, int p, const char *how);
          app_mmap_postcheck(base, (uint64_t)len, (int)prot, "anon"); }
        r->rax = base;
        break;
    }
    case LXS_mprotect: {
        int mrc = app_mprotect(r->rdi, r->rsi, (int)r->rdx);
        if (g_lx_mmap_trace)
            kprintf("[lxmmap] mprotect addr=%lx len=%lx prot=%ld -> %d\n",
                    (unsigned long)r->rdi, (unsigned long)r->rsi, (long)r->rdx, mrc);
        r->rax = (uint64_t)(mrc == 0 ? 0 : -(long)LX_EINVAL);
        break;
    }
    case LXS_munmap: {
        long urc = app_munmap(r->rdi, r->rsi);
        if ((long)r->rsi >= (1L << 30))
            kprintf("[lxmmap] BIG munmap: addr=%lx len=%lx (%ld MiB) -> %ld\n",
                    (unsigned long)r->rdi, (unsigned long)r->rsi,
                    (long)r->rsi >> 20, urc);
        r->rax = (uint64_t)(urc == 0 ? 0 : -(long)LX_EINVAL);
        break;
    }
    case LXS_getcpu_: {
        int cpu = smp_current_cpu();
        if (smp_cpu_count > 0 && (cpu < 0 || cpu >= smp_cpu_count)) cpu = (cpu < 0 ? 0 : cpu % smp_cpu_count);
        if (r->rdi) { if (!vmm_user_ok(r->rdi, 4)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; } *(uint32_t *)r->rdi = (uint32_t)cpu; }
        if (r->rsi) { if (!vmm_user_ok(r->rsi, 4)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; } *(uint32_t *)r->rsi = 0; }
        r->rax = 0;
        break;
    }
    case LXS_set_robust_list:
    case LXS_rseq:
        r->rax = (r->rax == LXS_rseq) ? (uint64_t)-(long)LX_ENOSYS : 0;
        break;
    case LXS_getuid: case LXS_geteuid:
    case LXS_getgid: case LXS_getegid:
        r->rax = 0;
        break;
    case LXS_getresuid_: case LXS_getresgid_: {
        for (int q = 0; q < 3; q++) {
            uint64_t up = q == 0 ? r->rdi : (q == 1 ? r->rsi : r->rdx);
            if (up && vmm_user_ok(up, 4)) *(uint32_t *)up = 0;
        }
        r->rax = 0;
        break;
    }
    case LXS_getpeername_: {
        int ty2 = app_fd_type((int)a1);
        if (!r->rsi || !vmm_user_ok(r->rsi, 16)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        uint8_t *o2 = (uint8_t *)r->rsi;
        for (int i = 0; i < 16; i++) o2[i] = 0;
        if (ty2 == 9 || ty2 == 10) {
            uint8_t pip[4] = {0,0,0,0}; uint16_t pport = 0;
            app_sock_peeraddr((int)a1, pip, &pport);
            *(uint16_t *)o2 = 2;
            o2[2] = (uint8_t)(pport >> 8); o2[3] = (uint8_t)(pport & 0xFF);
            for (int i = 0; i < 4; i++) o2[4 + i] = pip[i];
            if (r->rdx && vmm_user_ok(r->rdx, 4)) *(uint32_t *)r->rdx = 16;
        } else if (ty2 == 12 || ty2 == 13) {
            *(uint16_t *)o2 = 1;
            if (r->rdx && vmm_user_ok(r->rdx, 4)) *(uint32_t *)r->rdx = 2;
        } else { r->rax = (uint64_t)-(long)LX_ENOTSOCK; break; }
        r->rax = 0;
        break;
    }
    case LXS_statfs_: case LXS_fstatfs_: {
        uint64_t up2 = (r->rax == LXS_statfs_) ? r->rsi : r->rsi;
        if (!up2 || !vmm_user_ok(up2, 120)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        uint64_t *f = (uint64_t *)up2;
        for (int i = 0; i < 15; i++) f[i] = 0;
        f[0] = 0xEF53;
        f[1] = 4096;
        f[2] = 563200;
        f[3] = 280000;
        f[4] = 280000;
        f[5] = 65536;
        f[6] = 60000;
        f[8] = 255;
        f[9] = 4096;
        r->rax = 0;
        break;
    }
    case LXS_fallocate_: {
        long foff = (long)r->rdx, flen = (long)r->r10;
        if ((int)r->rsi == 0 && foff >= 0 && flen > 0 && app_memfd_size((int)a1) >= 0) {
            long want = foff + flen;
            long have = app_memfd_size((int)a1);
            long tr = (have >= want) ? 0 : app_ftruncate((int)a1, want);
            r->rax = (uint64_t)(tr == 0 ? 0 : -(long)LX_ENOSPC);
            break;
        }
        r->rax = (uint64_t)-(long)LX_EOPNOTSUPP;
        break;
    }
    case LXS_inotify_add_watch_: {
        if (!r->rsi || !vmm_user_str_ok(r->rsi, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        char xp[VFS_PATH_MAX]; const char *path = lx_xlate((const char *)r->rsi, xp, sizeof xp);
        int wd = app_inotify_add((int)a1, path, (unsigned)r->rdx);
        r->rax = (wd < 0) ? (uint64_t)-(long)LX_ENOENT : (uint64_t)wd;
        break;
    }
    case LXS_inotify_rm_watch_:
        r->rax = (app_inotify_rm((int)a1, (int)r->rsi) == 0) ? 0 : (uint64_t)-(long)LX_EINVAL;
        break;
    case LXS_inotify_init1_:
        { int ifd = app_inotify_init();
          if (ifd >= 0 && (a1 & LXO_NONBLOCK)) app_fd_set_nonblock(ifd, 1);
          if (ifd >= 0 && (a1 & LXO_CLOEXEC))  app_fd_set_cloexec(ifd, 1);
          r->rax = ifd < 0 ? (uint64_t)-(long)LX_EMFILE : (uint64_t)ifd; }
        break;
    case LXS_prlimit64:
        if (r->r10) {
            uint64_t *old = (uint64_t *)r->r10;
            if (!vmm_user_ok(r->r10, 16)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            uint64_t cur = ~0ull, mx = ~0ull;
            switch ((int)r->rsi) {
                case 7: cur = mx = (uint64_t)app_nfd_max();  break;
                case 6: cur = mx = (uint64_t)app_proc_max(); break;
                case 3: cur = mx = (uint64_t)app_stack_bytes(); break;
                default: break;
            }
            old[0] = cur; old[1] = mx;
        }
        r->rax = 0;
        break;
    case LXS_getrandom_: {
        long len = (long)r->rsi;
        if (len < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (len && !vmm_user_ok(r->rdi, (uint64_t)len)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        random_bytes((void *)r->rdi, (unsigned long)len);
        r->rax = (uint64_t)len;
        break;
    }
    case LXS_clock_gettime: {
        if (!vmm_user_ok(r->rsi, 16)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        uint64_t ns = timer_ns();
        uint64_t ms = ns / 1000000ull;
        int64_t *ts = (int64_t *)r->rsi;
        if (a1 == 0) {
            ts[0] = lx_realtime_sec();
            ts[1] = (int64_t)(ns % 1000000000ull);
        }
        else         { ts[0] = (int64_t)(ns / 1000000000ull); ts[1] = (int64_t)(ns % 1000000000ull); }
        (void)ms;
        r->rax = 0;
        break;
    }
    case LXS_fstat: {
        if (!vmm_user_ok(r->rsi, LXST_SIZE)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        r->rax = (uint64_t)lx_fstat_fill(a1, (uint8_t *)r->rsi);
        break;
    }
    case LXS_readlinkat:
    case LXS_readlink: {
        uint64_t up  = (r->rax == LXS_readlinkat) ? r->rsi : r->rdi;
        uint64_t ub  = (r->rax == LXS_readlinkat) ? r->rdx : r->rsi;
        uint64_t usz = (r->rax == LXS_readlinkat) ? r->r10 : r->rdx;
        const char *upath = (const char *)up;
        if (!upath || !vmm_user_str_ok(up, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }

        const char *vis = 0;
        char lbuf[VFS_PATH_MAX];

        if (str_starts_lx(upath, "/sys/")) {
            long n = vfs_readlink(upath, lbuf, usz < sizeof lbuf ? usz : sizeof lbuf);
            if (n < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
            if (!vmm_user_ok(ub, (uint64_t)n)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            for (long i = 0; i < n; i++) ((char *)(uintptr_t)ub)[i] = lbuf[i];
            r->rax = (uint64_t)n;
            break;
        }

        const char *pp = lx_proc_self_tail(upath);
        if (pp) {
            if (str_eq_lx(pp, "exe"))      vis = app_exe_str(app_current());
            else if (str_eq_lx(pp, "cwd")) vis = app_cwd_str(app_current());
            else if (str_eq_lx(pp, "root")) vis = "/";
            else if (pp[0] == 'f' && pp[1] == 'd' && pp[2] == '/') {
                int fd = 0, k = 3, any = 0;
                while (pp[k] >= '0' && pp[k] <= '9') { fd = fd * 10 + (pp[k] - '0'); k++; any = 1; }
                if (any && !pp[k]) vis = app_fd_path(fd);
            }
            if (!vis) { r->rax = (uint64_t)-(long)LX_ENOENT; break; }
        } else {
            const char *xp = lx_xlate(upath, lbuf, (int)sizeof lbuf);
            char tgt[VFS_PATH_MAX];
            long tn = vfs_readlink(xp, tgt, sizeof tgt - 1);
            if (tn < 0) {
                struct statx lsx;
                r->rax = (uint64_t)-(long)(vfs_lstat(xp, &lsx) == 0 ? LX_EINVAL : LX_ENOENT);
                break;
            }
            if (tn > (long)sizeof tgt - 1) tn = (long)sizeof tgt - 1;
            tgt[tn] = 0;
            for (long k = 0; k <= tn; k++) lbuf[k] = tgt[k];
            vis = lbuf;
        }
        if (!vis || !vis[0]) { r->rax = (uint64_t)-(long)LX_ENOENT; break; }
        int rl = 0; while (LX_ROOT[rl]) rl++;
        int match = 1; for (int k = 0; k < rl; k++) if (vis[k] != LX_ROOT[k]) { match = 0; break; }
        if (match && vis[rl] == '/')     vis = vis + rl;
        else if (match && vis[rl] == 0)  vis = "/";
        long vn = 0; while (vis[vn]) vn++;
        if ((long)usz < vn) vn = (long)usz;
        if (vn < 0 || !vmm_user_ok(ub, (uint64_t)vn)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        for (long k = 0; k < vn; k++) ((char *)ub)[k] = vis[k];
        r->rax = (uint64_t)vn;
        break;
    }
    case LXS_sigaltstack_: {
        task_t *st = task_self();
        if (!st) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        uint64_t usp = r->rsp;
        int on = st->sig_alt_size && usp > st->sig_alt_base && usp <= st->sig_alt_base + st->sig_alt_size;
        uint64_t nsp = 0, nsz = 0; int32_t nfl = 0; int have_new = 0;
        if (r->rdi) {
            if (!vmm_user_ok(r->rdi, 24)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            nsp = *(const uint64_t *)r->rdi;
            nfl = *(const int32_t *)(r->rdi + 8);
            nsz = *(const uint64_t *)(r->rdi + 16);
            have_new = 1;
        }
        uint64_t osp = st->sig_alt_base, osz = st->sig_alt_size;
        int32_t ofl = !osz ? 2 : on ? 1 : 0;
        if (have_new) {
            int32_t mode = nfl & ~(int32_t)(1u << 31);
            if (on) { r->rax = (uint64_t)-(long)LX_EPERM; break; }
            if (mode != 0 && mode != 1 && mode != 2) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
            if (mode == 2) { st->sig_alt_base = 0; st->sig_alt_size = 0; }
            else {
                if (nsz < 2048) { r->rax = (uint64_t)-(long)LX_ENOMEM; break; }
                st->sig_alt_base = nsp; st->sig_alt_size = nsz;
            }
        }
        if (r->rsi) {
            if (!vmm_user_ok(r->rsi, 24)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            uint8_t *o = (uint8_t *)r->rsi;
            *(uint64_t *)o = osp;
            *(int32_t *)(o + 8) = ofl;
            *(int32_t *)(o + 12) = 0;
            *(uint64_t *)(o + 16) = osz;
        }
        r->rax = 0;
        break;
    }
    case LXS_close_range_: {
        long crc = app_close_range((unsigned)a1, (unsigned)r->rsi, (int)r->rdx);
        r->rax = (uint64_t)(crc == 0 ? 0 : -(long)LX_EINVAL);
        break;
    }
    case LXS_open_:
    case LXS_openat_: {
        if (r->rax == LXS_open_) {
            uint64_t p_ = r->rdi, f_ = r->rsi;
            r->rsi = p_; r->rdx = f_;
        }
        const char *upath = (const char *)r->rsi;
        if (!upath || !vmm_user_str_ok(r->rsi, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        char xp[VFS_PATH_MAX]; const char *path = lx_xlate_at((long)r->rdi, upath, xp, sizeof xp);
        {
            const char *t = "/dev/tty";
            int k = 0; while (t[k] && upath[k] == t[k]) k++;
            if (!t[k] && !upath[k]) {
                int tfd = app_open_console_alias();
                r->rax = (tfd < 0) ? (uint64_t)-(long)LX_ENODEV : (uint64_t)tfd;
                break;
            }
        }
        {
            const char *t = "/dev/shm/";
            int k = 0; while (t[k] && upath[k] == t[k]) k++;
            if (!t[k] && upath[k]) {
                long sflags = (long)r->rdx;
                int sfd = app_shm_fd(upath + k, (sflags & LXO_CREAT) ? 1 : 0,
                                     (sflags & 0200 ) ? 1 : 0);
                r->rax = (sfd < 0) ? (uint64_t)(long)sfd : (uint64_t)sfd;
                break;
            }
        }
        {
            const char *tail = lx_proc_self_tail(upath);
            if (tail && tail[0] == 'f' && tail[1] == 'd' && tail[2] == '/' && tail[3]) {
                int pfd = 0, k = 3;
                while (tail[k] >= '0' && tail[k] <= '9') { pfd = pfd * 10 + (tail[k] - '0'); k++; }
                int ty = (!tail[k] && k > 3) ? app_fd_type(pfd) : -1;
                if (ty == 3) {
                    long rfd = app_fcntl(pfd, 0 , 0);
                    if (rfd >= 0 && ((long)r->rdx & LXO_CLOEXEC)) app_fd_set_cloexec((int)rfd, 1);
                    r->rax = (rfd < 0) ? (uint64_t)-(long)LX_EMFILE : (uint64_t)rfd;
                    break;
                }
                if (ty == 2) {
                    const char *fpath = app_fd_path_of(pfd);
                    if (fpath && fpath[0]) {
                        long rl = (long)r->rdx; int rf = 0;
                        if (rl & (LXO_WRONLY | LXO_RDWR)) rf |= O_WRONLY;
                        if (rl & LXO_TRUNC)  rf |= O_TRUNC;
                        if (rl & LXO_APPEND) rf |= O_APPEND;
                        int rfd = app_open(fpath, rf);
                        if (rfd >= 0 && (rl & LXO_CLOEXEC)) app_fd_set_cloexec(rfd, 1);
                        r->rax = (rfd < 0) ? (uint64_t)-(long)LX_ENOENT : (uint64_t)rfd;
                        break;
                    }
                }
            }
        }
        long lf = (long)r->rdx, nf = 0;
        {   struct statx osx;
            int ex = (vfs_lstat(path, &osx) == 0);
            int islnk = ex && (osx.stx_mode & 0170000u) == 0120000u;
            if (ex && (lf & LXO_CREAT) && (lf & LXO_EXCL)) { r->rax = (uint64_t)-(long)LX_EEXIST; break; }
            if (islnk && (lf & LXO_NOFOLLOW)) { r->rax = (uint64_t)-(long)LX_ELOOP; break; }
            if (lf & LXO_DIRECTORY) {
                struct statx dsx;
                if (vfs_stat(path, &dsx) != 0) { r->rax = (uint64_t)-(long)LX_ENOENT; break; }
                if ((dsx.stx_mode & 0170000u) != 0040000u) { r->rax = (uint64_t)-(long)LX_ENOTDIR; break; }
            }
        }
        if (lf & (LXO_WRONLY | LXO_RDWR)) nf |= O_WRONLY;
        if (lf & LXO_CREAT)  nf |= O_CREAT;
        if (lf & LXO_TRUNC)  nf |= O_TRUNC;
        if (lf & LXO_APPEND) nf |= O_APPEND;
        int fd = app_open(path, (int)nf);
        if (fd >= 0) {
            if (lf & LXO_CLOEXEC)  app_fd_set_cloexec(fd, 1);
            if (lf & LXO_NONBLOCK) app_fd_set_nonblock(fd, 1);
            { int e = 0; while (path[e]) e++;
              if (e > 5 && path[e-5]=='.' && path[e-4]=='h' && path[e-3]=='t'
                         && path[e-2]=='m' && path[e-1]=='l') {
                  g_html_opens++;
                  kprintf("[linuxabi] OPENED AN HTML FILE: %s -> fd %d "
                          "(so the document loader did reach it)\n", path, fd);
                  lx_watch_fd(fd);
              } }
            r->rax = (uint64_t)fd; break;
        }
        struct statx exs;
        int exists = (vfs_stat(path, &exs) == 0);
        if (exists) { r->rax = (uint64_t)-(long)LX_EMFILE; break; }
        kprintf("[linuxabi] openat(%s) -> ENOENT\n", path);
        r->rax = (uint64_t)-(long)LX_ENOENT;
        break;
    }
    case LXS_read_: {
        long n = (long)r->rdx;
        if (n < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (n && !vmm_user_ok(r->rsi, (uint64_t)n)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        if (a1 == 0 && !app_fd_is_open(0) && !app_out_to()) { r->rax = 0; break; }
        long got = app_fd_read((int)a1, (void *)r->rsi, (unsigned long)n);
        if (lx_watched((int)a1)) lx_watch_report("read", (int)a1, -1, got);
        r->rax = (got < 0) ? (uint64_t)lx_fd_err(got) : (uint64_t)got;
        break;
    }
    case LXS_close_:
        if (g_net_trace && app_fd_type((int)a1) == 10) {
            kprintf("[nettrace] t=%lums pid %d CLOSES socket fd %ld -- what it did while waiting:\n",
                    (unsigned long)timer_ms(), app_current_pid(), a1);
            lx_trace_dump_last("that socket's last seconds", 48);
        }
        {
            int cl_sock = (app_fd_type((int)a1) == 10 || app_fd_type((int)a1) == 16 ||
                           app_fd_type((int)a1) == 12 || app_fd_type((int)a1) == 15);
            int cl_rc;
            if (cl_sock) { __asm__ volatile("sti"); cl_rc = app_fd_close((int)a1); __asm__ volatile("cli"); }
            else cl_rc = app_fd_close((int)a1);
            if (cl_rc == 0) { lx_unwatch((int)a1); r->rax = 0; break; }
        }
        r->rax = (a1 >= 0 && a1 <= 2) ? 0 : (uint64_t)-(long)LX_EBADF;
        break;
    case LXS_lseek_: {
        long off = app_lseek((int)a1, (long)r->rsi, (int)r->rdx);
        if (off >= 0) { r->rax = (uint64_t)off; break; }
        r->rax = (uint64_t)-(long)(app_fd_is_open((int)a1) ? LX_ESPIPE : LX_EBADF);
        break;
    }
    case LXS_stat_:
    case LXS_lstat_:
    case LXS_newfstatat: {
        int by_path = (r->rax == LXS_stat_ || r->rax == LXS_lstat_);
        int nofollow = (r->rax == LXS_lstat_) ||
                       (r->rax == LXS_newfstatat && (r->r10 & LX_AT_SYMLINK_NOFOLLOW));
        uint64_t upath_u = by_path ? r->rdi : r->rsi;
        uint64_t ubuf_u  = by_path ? r->rsi : r->rdx;
        const char *upath = (const char *)upath_u;
        if (!upath || !vmm_user_str_ok(upath_u, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        if (!vmm_user_ok(ubuf_u, LXST_SIZE)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        if (!upath[0]) {
            if (by_path || !(r->r10 & LX_AT_EMPTY_PATH)) { r->rax = (uint64_t)-(long)LX_ENOENT; break; }
            if ((long)r->rdi != LX_AT_FDCWD) { r->rax = (uint64_t)lx_fstat_fill((long)r->rdi, (uint8_t *)ubuf_u); break; }
            upath = ".";
        }
        char xp[VFS_PATH_MAX]; const char *path = lx_xlate_at((long)r->rdi, upath, xp, sizeof xp);
        r->rdx = ubuf_u;
        struct statx sx;
        if ((nofollow ? vfs_lstat(path, &sx) : vfs_stat(path, &sx)) != 0) {
            if (g_lx_statfail < 400) {
                g_lx_statfail++;
                kprintf("[linuxabi] stat(\"%s\") -> \"%s\": no such path\n", upath, path);
            }
            r->rax = (uint64_t)-(long)LX_ENOENT; break;
        }
        uint8_t *st = (uint8_t *)r->rdx;
        for (int i = 0; i < LXST_SIZE; i++) st[i] = 0;
        int isdir = (sx.stx_mode & 0170000u) == 0040000u;
        *(uint32_t *)(st + LXST_O_MODE)    = (sx.stx_mode & 07777u)
                                             ? sx.stx_mode
                                             : (isdir ? (0040000u | 0755u) : (LX_S_IFREG | 0644u));
        *(uint64_t *)(st + LXST_O_NLINK)   = sx.stx_nlink ? sx.stx_nlink : (isdir ? 2u : 1u);
        *(int64_t  *)(st + LXST_O_ATIME)   = (int64_t)sx.stx_mtime;
        *(int64_t  *)(st + LXST_O_MTIME)   = (int64_t)sx.stx_mtime;
        *(int64_t  *)(st + LXST_O_CTIME)   = (int64_t)sx.stx_mtime;
        *(int64_t  *)(st + LXST_O_SIZE)    = (int64_t)sx.stx_size;
        *(int64_t  *)(st + LXST_O_BLKSIZE) = 4096;
        *(int64_t  *)(st + LXST_O_BLOCKS)  = (int64_t)((sx.stx_size + 511) / 512);
        *(uint64_t *)(st + LXST_O_INO)     = sx.stx_ino;
        *(uint64_t *)(st + LXST_O_DEV)     = LX_FAKE_DEV;
        *(uint64_t *)(st + LXST_O_RDEV)    = sx.stx_rdev;
        r->rax = 0;
        break;
    }
    case LXS_fsync_:
    case LXS_fdatasync_:
        r->rax = app_fd_is_open((int)a1) ? 0 : (uint64_t)-(long)LX_EBADF;
        break;
    case LXS_rename_: {
        if (!vmm_user_str_ok(r->rdi, LX_STRMAX) || !vmm_user_str_ok(r->rsi, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        char op[VFS_PATH_MAX], np[VFS_PATH_MAX];
        char ox[VFS_PATH_MAX], nx[VFS_PATH_MAX];
        const char *o = lx_xlate((const char *)r->rdi, ox, sizeof ox);
        const char *n = lx_xlate((const char *)r->rsi, nx, sizeof nx);
        int k = 0; while (o[k] && k < VFS_PATH_MAX - 1) { op[k] = o[k]; k++; } op[k] = 0;
        k = 0; while (n[k] && k < VFS_PATH_MAX - 1) { np[k] = n[k]; k++; } np[k] = 0;
        r->rax = (vfs_rename_path(op, np) == 0) ? 0 : (uint64_t)-(long)LX_ENOENT;
        break;
    }
    case LXS_getdents64: {
        long cap = (long)r->rdx;
        if (cap <= 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (!vmm_user_ok(r->rsi, (uint64_t)cap)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        const char *dp = app_fd_path((int)a1);
        if (!dp) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
        long start = app_lseek((int)a1, 0, 1 );
        if (start < 0) start = 0;
        int dpid = app_current_pid(), n = 0;
        vfs_dirent *ents = (start > 0) ? dsnap_take(dpid, (int)a1, dp, &n) : 0;
        if (!ents) {
            int ecap = 1024;
            vfs_dirent *tmp = kmalloc((unsigned long)ecap * sizeof *tmp);
            if (!tmp) { ecap = 256; tmp = kmalloc((unsigned long)ecap * sizeof *tmp); }
            if (!tmp) { r->rax = (uint64_t)-(long)LX_ENOMEM; break; }
            n = vfs_list_path(dp, tmp, ecap);
            if (n < 0) { kfree(tmp); r->rax = (uint64_t)-(long)LX_ENOTDIR; break; }
            if (n == ecap)
                kprintf("[linuxabi] getdents64(%s): at least %d entries -- listing TRUNCATED\n", dp, ecap);
            ents = n ? kmalloc((unsigned long)n * sizeof *ents) : 0;
            if (ents) { for (int i = 0; i < n; i++) ents[i] = tmp[i]; kfree(tmp); }
            else ents = tmp;
        }
        uint8_t *out = (uint8_t *)r->rsi;
        long used = 0; int emitted = 0;
        for (int i = (int)start; i < n; i++) {
            int nl = 0; while (ents[i].name[nl]) nl++;
            long rec = (19 + nl + 1 + 7) & ~7L;
            if (used + rec > cap) break;
            uint8_t *e = out + used;
            *(uint64_t *)(e + 0)  = (uint64_t)(i + 2);
            *(int64_t  *)(e + 8)  = (int64_t)(i + 1);
            *(uint16_t *)(e + 16) = (uint16_t)rec;
            e[18] = 0 ;
            for (int k = 0; k < nl; k++) e[19 + k] = (uint8_t)ents[i].name[k];
            e[19 + nl] = 0;
            used += rec; emitted++;
        }
        app_lseek((int)a1, start + emitted, 0 );
        if (emitted && start + emitted < n) {
            vfs_dirent *old = dsnap_put(dpid, (int)a1, dp, ents, n);
            if (old) kfree(old);
        } else if (ents) kfree(ents);
        r->rax = (uint64_t)used;
        break;
    }
    case LXS_clone_:
        if (!(r->rdi & LX_CLONE_VM) && r->rsi == 0) { r->rax = (uint64_t)app_fork(r); break; }
        if ((r->rdi & LX_CLONE_THREAD) && r->rsi) {
            long tid = app_clone_linux(r, (unsigned long)r->rdi, r->rsi, r->rdx, r->r10, r->r8);
            r->rax = (tid < 0) ? (uint64_t)-(long)LX_EAGAIN : (uint64_t)tid;
            break;
        }
        if (r->rsi) {
            if (r->rdi & LX_CLONE_VM) { r->rax = (uint64_t)app_vfork_at(r, r->rsi); break; }
            r->rax = (uint64_t)app_fork_at(r, r->rsi); break;
        }
        r->rax = (uint64_t)-(long)LX_ENOSYS;
        break;
    case LXS_clone3_: {
        if ((long)r->rsi < 64 || !vmm_user_ok(r->rdi, 64)) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        const uint64_t *ca = (const uint64_t *)r->rdi;
        uint64_t cflags = ca[0], cstack = ca[5], cssize = ca[6];
        if (!(cflags & LX_CLONE_VM) && !cstack) { r->rax = (uint64_t)app_fork(r); break; }
        if ((cflags & LX_CLONE_THREAD) && cstack) {
            long tid = app_clone_linux(r, (unsigned long)cflags, cstack + cssize,
                                       ca[3] , ca[2] , ca[7] );
            r->rax = (tid < 0) ? (uint64_t)-(long)LX_EAGAIN : (uint64_t)tid;
            break;
        }
        if (cstack) {
            if (cflags & LX_CLONE_VM) { r->rax = (uint64_t)app_vfork_at(r, cstack + cssize); break; }
            r->rax = (uint64_t)app_fork_at(r, cstack + cssize); break;
        }
        r->rax = (uint64_t)-(long)LX_ENOSYS;
        break;
    }
    case LXS_getcwd_: {
        long cap = (long)r->rsi;
        if (cap <= 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (!vmm_user_ok(r->rdi, (uint64_t)cap)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        char cw[VFS_PATH_MAX];
        long n = app_getcwd(cw, sizeof cw);
        if (n < 0) { cw[0] = '/'; cw[1] = 0; n = 1; }
        const char *cp = cw;
        { const char *pre = LX_ROOT; int k = 0;
          while (pre[k] && cw[k] == pre[k]) k++;
          if (!pre[k]) { cp = (cw[k] == '/') ? cw + k : "/"; } }
        long len = 0; while (cp[len]) len++;
        if (len + 1 > cap) { r->rax = (uint64_t)-(long)LX_ERANGE; break; }
        char *out = (char *)r->rdi;
        for (long i = 0; i <= len; i++) out[i] = cp[i];
        r->rax = (uint64_t)(len + 1);
        break;
    }
    case LXS_sysinfo_: {
        if (!vmm_user_ok(r->rdi, 112)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        uint8_t *si = (uint8_t *)r->rdi;
        for (int i = 0; i < 112; i++) si[i] = 0;
        *(int64_t  *)(si + 0)   = (int64_t)(timer_ms() / 1000);
        *(uint64_t *)(si + 32)  = pmm_total_bytes();
        *(uint64_t *)(si + 40)  = pmm_free_bytes();
        *(uint16_t *)(si + 80)  = 1;
        *(uint32_t *)(si + 104) = 1;
        r->rax = 0;
        break;
    }
    case LXS_gettimeofday_: {
        if (r->rdi) {
            if (!vmm_user_ok(r->rdi, 16)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            int64_t *tv = (int64_t *)r->rdi;
            uint64_t ms = timer_ms();
            tv[0] = lx_realtime_sec();
            tv[1] = (int64_t)((ms % 1000) * 1000);
        }
        r->rax = 0;
        break;
    }
    case LXS_umask_:
        r->rax = 022;
        break;
    case LXS_chmod_:
    case LXS_fchmod_:
    case LXS_fchmodat_:
        r->rax = 0;
        break;
    case LXS_fork_:
    case LXS_vfork_:
        r->rax = (uint64_t)app_fork(r);
        break;
    case LXS_execve_: {
        const char *path = (const char *)r->rdi;
        if (!path || !vmm_user_str_ok(r->rdi, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
#define LX_EXEC_ARGS 512
#define LX_EXEC_POOL (LX_EXEC_ARGS * 256)
        char *apool = kmalloc(LX_EXEC_POOL);
        char *ebuf_pool = kmalloc(LX_EXEC_POOL);
        char (*abuf)[256] = (char (*)[256])apool;
        char (*ebuf)[256] = (char (*)[256])ebuf_pool;
        const char **av = kmalloc((LX_EXEC_ARGS + 1) * sizeof *av);
        const char **ev = kmalloc((LX_EXEC_ARGS + 1) * sizeof *ev);
        if (!abuf || !ebuf || !av || !ev) {
            if (abuf) kfree(abuf); if (ebuf) kfree(ebuf);
            if (av) kfree(av); if (ev) kfree(ev);
            r->rax = (uint64_t)-(long)LX_ENOMEM; break;
        }
        int na = 0, ne = 0;
        const char *const *uav = (const char *const *)r->rsi;
        const char *const *uev = (const char *const *)r->rdx;
        if (uav && vmm_user_ok(r->rsi, sizeof(char *))) {
            unsigned long ao = 0; int atoobig = 0;
            for (; na < LX_EXEC_ARGS && uav[na]; na++) {
                const char *sp = uav[na];
                if (!vmm_user_str_ok((uint64_t)sp, LX_ARGSTRMAX)) break;
                unsigned long len = 0;
                while (sp[len] && ao + len + 1 < LX_EXEC_POOL) len++;
                if (sp[len]) { atoobig = 1; break; }
                for (unsigned long q = 0; q <= len; q++) apool[ao + q] = sp[q];
                av[na] = apool + ao;
                ao += len + 1;
            }
            if (atoobig) {
                kprintf("[linuxabi] execve(%s): argument %d does not fit the %d-byte argument "
                        "pool -- returning E2BIG rather than a SHORTENED command line\n",
                        path, na, LX_EXEC_POOL);
                kfree(abuf); kfree(ebuf); kfree(av); kfree(ev);
                r->rax = (uint64_t)-(long)LX_E2BIG; break;
            }
            if (na == LX_EXEC_ARGS && uav[na])
                kprintf("[linuxabi] execve(%s): argv TRUNCATED at %d -- the program will see a short command line\n",
                        path, LX_EXEC_ARGS);
        }
        av[na] = 0;
        {   extern unsigned long g_claude_exec_ms;
            const char *e = path;
            for (int i = 0; e && e[i]; i++)
                if (e[i]=='c'&&e[i+1]=='l'&&e[i+2]=='a'&&e[i+3]=='u'&&e[i+4]=='d'&&e[i+5]=='e') {
                    g_claude_exec_ms = timer_ms();
                    kprintf("[claude] LAUNCHED at %lu ms since boot\n", g_claude_exec_ms);
                    break;
                }
        }
        if (na > 0) {
            if (na >= 4)
                kprintf("[exec] pid %d -> %s (%d args, type '%s', from pid %s)\n",
                        app_sys_getpid(), path, na, av[na - 1], av[na - 3]);
            else
                kprintf("[exec] pid %d -> %s (%d args, argv1 '%s')\n",
                        app_sys_getpid(), path, na, na > 1 ? av[1] : "");
        }
        if (uev && vmm_user_ok(r->rdx, sizeof(char *))) {
            unsigned long eo = 0; int etoobig = 0;
            for (; ne < LX_EXEC_ARGS && uev[ne]; ne++) {
                const char *sp = uev[ne];
                if (!vmm_user_str_ok((uint64_t)sp, LX_ARGSTRMAX)) break;
                unsigned long len = 0;
                while (sp[len] && eo + len + 1 < LX_EXEC_POOL) len++;
                if (sp[len]) { etoobig = 1; break; }
                for (unsigned long q = 0; q <= len; q++) ebuf_pool[eo + q] = sp[q];
                ev[ne] = ebuf_pool + eo;
                eo += len + 1;
            }
            if (etoobig) {
                kprintf("[linuxabi] execve(%s): environment entry %d does not fit the %d-byte "
                        "pool -- returning E2BIG rather than a TRUNCATED variable\n",
                        path, ne, LX_EXEC_POOL);
                kfree(abuf); kfree(ebuf); kfree(av); kfree(ev);
                r->rax = (uint64_t)-(long)LX_E2BIG; break;
            }
            if (ne == LX_EXEC_ARGS && uev[ne])
                kprintf("[linuxabi] execve(%s): envp TRUNCATED at %d\n", path, LX_EXEC_ARGS);
        }
        ev[ne] = 0;
        char pbuf[VFS_PATH_MAX];
        { char t[VFS_PATH_MAX]; const char *xp = lx_xlate(path, t, sizeof t);
          int k = 0; while (xp[k] && k < (int)sizeof pbuf - 1) { pbuf[k] = xp[k]; k++; } pbuf[k] = 0; }
        char a0buf[128];
        { const char *a0 = (na > 0 && av[0]) ? av[0] : "<none>";
          int k = 0; while (a0[k] && k < (int)sizeof a0buf - 1) { a0buf[k] = a0[k]; k++; } a0buf[k] = 0; }
        long xrc = app_execve_linux(r, pbuf, av, ev);
        kfree(abuf); kfree(ebuf); kfree(av); kfree(ev);
        if (xrc < 0) {
            kprintf("[linuxabi] execve(\"%s\") -> ENOENT (raw=\"%s\" ptr=%lx readable=%d argv0=\"%s\" na=%d) (child exits 127)\n",
                    pbuf, (path && vmm_user_str_ok(r->rdi, LX_STRMAX)) ? path : "<unreadable>",
                    (unsigned long)r->rdi, (path && vmm_user_str_ok(r->rdi, LX_STRMAX)) ? 1 : 0,
                    a0buf, na);
            r->rax = (uint64_t)-(long)LX_ENOENT;
        }
        break;
    }
    case LXS_wait4_: {
        int st = 0;
        int ks = 0;
        long got = app_wait4_sig((int)a1, &st, &ks, ((int)a3 & LX_WNOHANG) != 0);
        if (got < 0) { r->rax = (uint64_t)-(long)LX_ECHILD; break; }
        if (got == 0) { r->rax = 0; break; }
        if (r->rsi) {
            if (!vmm_user_ok(r->rsi, 4)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            *(int *)r->rsi = ks ? (ks & 0x7F) : ((st & 0xFF) << 8);
        }
        if (r->r10 && vmm_user_ok(r->r10, 144))
            for (int i = 0; i < 144; i++) ((uint8_t *)r->r10)[i] = 0;
        r->rax = (uint64_t)got;
        break;
    }
    case LXS_waitid_: {
        int idtype = (int)a1, id = (int)r->rsi;
        uint64_t sip = r->rdx; int opts = (int)r->r10;
        if (sip && !vmm_user_ok(sip, 128)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        struct siginfo si;
        for (unsigned i = 0; i < sizeof si; i++) ((char *)&si)[i] = 0;
        long got = app_waitid(idtype, id, &si, opts & (LX_WNOHANG | LX_WNOWAIT));
        if (got < 0) { r->rax = (uint64_t)-(long)LX_ECHILD; break; }
        if (sip) {
            uint8_t *o = (uint8_t *)sip;
            for (int i = 0; i < 128; i++) o[i] = 0;
            if (si.si_pid) {
                *(int *)(o + 0)  = 17;
                *(int *)(o + 4)  = 0;
                *(int *)(o + 8)  = si.si_code;
                *(int *)(o + 16) = si.si_pid;
                *(int *)(o + 20) = 0;
                *(int *)(o + 24) = si.si_status;
            }
        }
        r->rax = 0;
        break;
    }
    case LXS_fchown_: {
        if (!app_fd_is_open((int)a1)) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
        r->rax = 0;
        break;
    }
    case LXS_pipe_:
    case LXS_pipe2_: {
        if (!vmm_user_ok(r->rdi, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        int fds[2];
        long pf = (r->rax == LXS_pipe2_) ? (long)r->rsi : 0;
        if (app_pipe2(fds, (pf & LXO_CLOEXEC) ? O_CLOEXEC : 0) < 0) { r->rax = (uint64_t)-(long)LX_EMFILE; break; }
        if (pf & LXO_NONBLOCK) { app_fd_set_nonblock(fds[0], 1); app_fd_set_nonblock(fds[1], 1); }
        ((int *)r->rdi)[0] = fds[0]; ((int *)r->rdi)[1] = fds[1];
        r->rax = 0;
        break;
    }
    case LXS_dup_: {
        long nf = app_fcntl((int)a1, 0 , 0);
        r->rax = (nf < 0) ? (uint64_t)-(long)LX_EBADF : (uint64_t)nf;
        break;
    }
    case LXS_dup2_: {
        int nf = app_dup2((int)a1, (int)r->rsi);
        r->rax = (nf < 0) ? (uint64_t)-(long)LX_EBADF : (uint64_t)nf;
        break;
    }
    case LXS_dup3_: {
        int of = (int)a1, nfd = (int)r->rsi;
        if (of == nfd) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        int d3 = app_dup3(of, nfd, (r->rdx & LXO_CLOEXEC) ? O_CLOEXEC : 0);
        r->rax = (d3 < 0) ? (uint64_t)-(long)LX_EBADF : (uint64_t)d3;
        break;
    }
    case LXS_flock_: {
        const char *fp2 = app_fd_path((int)a1);
        if (!fp2) {
            r->rax = (uint64_t)-(long)(app_fd_is_open((int)a1) ? LX_EINVAL : LX_EBADF);
            break;
        }
        long lo = flock_op(fp2, app_current_pid(), (int)r->rsi);
        r->rax = (lo < 0) ? (uint64_t)-(long)LX_EAGAIN : 0;
        break;
    }
    case LXS_fcntl_: {
        long cmd = (long)r->rsi, arg = (long)r->rdx;
        if (cmd == 1033 || cmd == 1034) {
            long sl = app_memfd_seal((int)a1, cmd == 1033 ? (unsigned)arg : 0u);
            r->rax = (sl < 0) ? (uint64_t)-(long)LX_EINVAL
                              : (cmd == 1034 ? (uint64_t)sl : 0ull);
            break;
        }
        if (cmd == 3) {
            r->rax = 2 | (app_fd_nonblock((int)a1) ? 04000u : 0u);
            break;
        }
        if (cmd == 4) {
            if (app_fd_set_nonblock((int)a1, (arg & 04000) ? 1 : 0) != 0) { r->rax = 0; break; }
            r->rax = 0;
            break;
        }
        if (cmd == 5 || cmd == 6 || cmd == 7 ||
            cmd == 36 || cmd == 37 || cmd == 38) {
            if (!vmm_user_ok(arg, 32)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            const char *lp = app_fd_path((int)a1);
            if (!lp) {
                r->rax = (uint64_t)-(long)(app_fd_is_open((int)a1) ? LX_EINVAL : LX_EBADF);
                break;
            }
            uint8_t *fl = (uint8_t *)arg;
            int ltype  = *(int16_t *)(fl + 0);
            int whence = *(int16_t *)(fl + 2);
            long lstart = (long)*(int64_t *)(fl + 8);
            long llen   = (long)*(int64_t *)(fl + 16);
            if (whence == 1) {
                long cur = app_lseek((int)a1, 0, 1);
                if (cur < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
                lstart += cur;
            } else if (whence == 2) {
                struct statx sx;
                if (vfs_stat(lp, &sx) != 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
                lstart += (long)sx.stx_size;
            } else if (whence != 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
            if (lstart < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
            int lpid = app_current_pid();
            if (cmd == 5 || cmd == 36) {
                int hp, ht; long hs, hl;
                if (rlock_get(lp, lpid, ltype, lstart, llen, &hp, &ht, &hs, &hl)) {
                    *(int16_t *)(fl + 0) = (int16_t)ht;
                    *(int64_t *)(fl + 8) = hs;
                    *(int64_t *)(fl + 16) = hl;
                    *(int32_t *)(fl + 24) = hp;
                } else *(int16_t *)(fl + 0) = 2;
                *(int16_t *)(fl + 2) = 0;
                r->rax = 0;
                break;
            }
            int blocking = (cmd == 7 || cmd == 38);
            long lr = rlock_set(lp, lpid, ltype, lstart, llen, blocking);
            r->rax = (lr < 0) ? (uint64_t)-(long)LX_EAGAIN : 0;
            break;
        }
        long fr = app_fcntl((int)a1, (int)cmd, arg);
        r->rax = (fr < 0)
            ? (uint64_t)-(long)(app_fd_is_open((int)a1) ? LX_EINVAL : LX_EBADF)
            : (uint64_t)fr;
        break;
    }
    case LXS_getrusage_: {
        if (!vmm_user_ok(r->rsi, 144)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        uint8_t *ru = (uint8_t *)r->rsi;
        for (int i = 0; i < 144; i++) ru[i] = 0;
        uint64_t ms = timer_ms();
        *(int64_t *)(ru + 0) = (int64_t)(ms / 1000);
        *(int64_t *)(ru + 8) = (int64_t)((ms % 1000) * 1000);
        r->rax = 0;
        break;
    }
    case LXS_time_:
        if (r->rdi) {
            if (!vmm_user_ok(r->rdi, 8)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
            *(int64_t *)r->rdi = lx_realtime_sec();
        }
        r->rax = (uint64_t)lx_realtime_sec();
        break;
    case 112:
        r->rax = (uint64_t)app_setsid();
        break;
    case 111: {
        r->rax = (uint64_t)app_getpgid(0);
        break;
    }
    case LXS_getppid_:
        r->rax = (uint64_t)app_sys_getppid();
        break;
    case LXS_pread64_: {
        long n = (long)r->rdx; uint64_t off = r->r10;
        if (n < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (n && !vmm_user_ok(r->rsi, (uint64_t)n)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        const char *fp = app_fd_path((int)a1);
        if (!fp) {
            if (!app_fd_is_open((int)a1)) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
            if (app_fd_type((int)a1) == 3) {
                long save = app_lseek((int)a1, 0, 1 );
                if (app_lseek((int)a1, (long)off, 0 ) < 0) {
                    r->rax = (uint64_t)-(long)LX_EINVAL; break;
                }
                long got2 = app_fd_read((int)a1, (void *)r->rsi, (unsigned long)n);
                if (save >= 0) app_lseek((int)a1, save, 0);
                r->rax = (got2 < 0) ? (uint64_t)lx_fd_err(got2) : (uint64_t)got2;
                break;
            }
            r->rax = (uint64_t)-(long)LX_ESPIPE;
            break;
        }
        long got = vfs_pread(fp, (void *)r->rsi, (unsigned long)n, off);
        r->rax = (got < 0) ? (uint64_t)-(long)LX_EIO : (uint64_t)got;
        break;
    }
    case LXS_pwrite64_: {
        long n = (long)r->rdx; uint64_t off = r->r10;
        if (n < 0) { r->rax = (uint64_t)-(long)LX_EINVAL; break; }
        if (n && !vmm_user_ok(r->rsi, (uint64_t)n)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        const char *wp = app_fd_path((int)a1);
        if (!wp) {
            if (!app_fd_is_open((int)a1)) { r->rax = (uint64_t)-(long)LX_EBADF; break; }
            if (app_fd_type((int)a1) == 3) {
                long save = app_lseek((int)a1, 0, 1 );
                if (app_lseek((int)a1, (long)off, 0 ) < 0) {
                    r->rax = (uint64_t)-(long)LX_EINVAL; break;
                }
                long put = app_fd_write((int)a1, (const void *)r->rsi, (unsigned long)n);
                if (save >= 0) app_lseek((int)a1, save, 0);
                r->rax = (put < 0) ? (uint64_t)lx_fd_err(put) : (uint64_t)put;
                break;
            }
            r->rax = (uint64_t)-(long)LX_ESPIPE;
            break;
        }
        long put = vfs_pwrite(wp, (const void *)r->rsi, (unsigned long)n, off);
        r->rax = (put < 0) ? (uint64_t)-(long)LX_EIO : (uint64_t)put;
        break;
    }
    case LXS_access_:
    case LXS_faccessat_: {
        uint64_t pa = (r->rax == LXS_access_) ? r->rdi : r->rsi;
        const char *up = (const char *)pa;
        if (!up || !vmm_user_str_ok(pa, LX_STRMAX)) { r->rax = (uint64_t)-(long)LX_EFAULT; break; }
        long adir = (r->rax == LXS_access_) ? LX_AT_FDCWD : (long)r->rdi;
        char xp[VFS_PATH_MAX]; const char *path = lx_xlate_at(adir, up, xp, sizeof xp);
        struct statx sx;
        if (vfs_stat(path, &sx) == 0) r->rax = 0;
        else {
            if (g_lx_statfail < 400) {
                g_lx_statfail++;
                kprintf("[linuxabi] access(\"%s\") -> \"%s\": no such path\n", up, path);
            }
            r->rax = (uint64_t)-(long)LX_ENOENT;
        }
        break;
    }
    case LXS_exit:
        if (!app_is_main_thread()) {
            extern int g_lx_syshist;
            if (g_lx_syshist)
                kprintf("[syshist] thread %d '%s' exited with %ld after %lu syscall(s)\n",
                        task_current_id(), task_name_of(task_self()), a1,
                        (unsigned long)lx_thread_calls());
            app_thread_exit(); break;
        }
    case LXS_exit_group:
        kprintf("[linuxabi] guest exited with status %ld\n", a1);
        if (a1 != 0) lx_trace_dump_last("a non-zero exit", 20);
        app_sys_exit((int)a1);
        break;
    case 312:
    case 179: {
        int pid1 = (int)r->rdi, pid2 = (int)r->rsi, type = (int)r->rdx;
        int i1 = (int)r->r10, i2 = (int)r->r8;
        int me = app_current_pid();
        if (pid1 != pid2 || pid1 != me) { r->rax = (uint64_t)-(long)LX_EPERM; break; }
        switch (type) {
        case 0: {
            if (!app_fd_is_open(i1) || !app_fd_is_open(i2)) {
                r->rax = (uint64_t)-(long)LX_EBADF; break;
            }
            if (i1 == i2) { r->rax = 0; break; }
            const char *p1 = app_fd_path_of(i1), *p2 = app_fd_path_of(i2);
            int same = (p1 && p2 && p1[0] && p2[0]);
            if (same) { for (int k = 0;; k++) { if (p1[k] != p2[k]) { same = 0; break; }
                                                if (!p1[k]) break; } }
            r->rax = same ? 0 : (i1 < i2 ? 1 : 2);
            break;
        }
        case 1:
        case 2:
        case 3:
        case 4:
        case 5:
        case 6:
            r->rax = 0;
            break;
        default:
            r->rax = (uint64_t)-(long)LX_EINVAL;
            break;
        }
        break;
    }
    case 251:
        r->rax = 0;
        break;
    case 252:
        r->rax = (2u << 13) | 4u;
        break;
    default:
        lx_unknown_count++;
        if (lx_unknown_count <= 40)
            kprintf("[linuxabi] ENOSYS: unimplemented Linux syscall %lu "
                    "(args %lx %lx %lx)\n", (unsigned long)r->rax,
                    (unsigned long)r->rdi, (unsigned long)r->rsi, (unsigned long)r->rdx);
        r->rax = (uint64_t)-(long)LX_ENOSYS;
        break;
    }
    { struct lxring_ent *re = &g_lxring[ring_slot & (LXRING_N - 1)];
      if (re->seq == ring_slot) re->ret = r->rax; }
    if ((long)r->rax == -(long)LX_EBADF) {
        static int dumped_pid[64]; static int ndumped;
        int pid_e = app_current_pid(), seen_e = 0;
        for (int i = 0; i < ndumped; i++) if (dumped_pid[i] == pid_e) { seen_e = 1; break; }
        if (!seen_e && ndumped < 64) {
            dumped_pid[ndumped++] = pid_e;
            uint32_t nr_e = g_lxring[ring_slot & (LXRING_N - 1)].seq == ring_slot
                          ? g_lxring[ring_slot & (LXRING_N - 1)].nr : 0xffffffffu;
            kprintf("[linuxabi] EBADF from %s(fd %lu) in pid %d tid %d -- so:\n",
                    lx_syscall_name(nr_e), (unsigned long)a1, pid_e, task_current_id());
            app_fd_dump("after an EBADF");
        }
    }
    if ((long)r->rax == -(long)LX_EAGAIN) {
        static struct { int tid; uint32_t nr; uint64_t fd; unsigned long n; } spin;
        uint32_t nr_s = g_lxring[ring_slot & (LXRING_N - 1)].seq == ring_slot
                      ? g_lxring[ring_slot & (LXRING_N - 1)].nr : 0xffffffffu;
        int tid_s = task_current_id();
        if (spin.tid == tid_s && spin.fd == a1) {
            spin.nr = nr_s;
            spin.n++;
            if (spin.n == 1000 || spin.n == 10000 || spin.n == 100000) {
                long nrd = -1; int rdy = app_fd_ready((app_t *)app_current(), (int)a1, POLLIN);
                int ty = app_fd_type((int)a1);
                (void)app_fd_nread((int)a1, &nrd);
                kprintf("[linuxabi] SPINNING: pid %d tid %d has had EAGAIN from %s(fd %lu) "
                        "%lu times in a row -- poll says %s, FIONREAD says %ld, and the fd is: ",
                        app_current_pid(), tid_s, lx_syscall_name(nr_s), (unsigned long)a1, spin.n,
                        (rdy & POLLIN) ? "READABLE" : "not readable", nrd);
                (void)ty;
                app_fd_print((int)a1);
                kprintf("\n");
                if (app_fd_type((int)a1) == 1) app_pipe_peers(app_fd_obj((int)a1));
                if (spin.n == 1000) lx_user_backtrace(r);
            }
        } else { spin.tid = tid_s; spin.nr = nr_s; spin.fd = a1; spin.n = 1; }
    }
    { extern int g_lx_syshist;
      if (g_lx_syshist) {
        long rv = (long)r->rax;
        unsigned long nr_ = g_lxring[ring_slot & (LXRING_N - 1)].seq == ring_slot
                          ? g_lxring[ring_slot & (LXRING_N - 1)].nr : 0;
        if (rv < 0 && rv > -4096) {
            int e = (int)-rv;
            if (e != LX_ENOENT && e != LX_EAGAIN && e != LX_EINTR) {
                static int shown;
                if (++shown <= 200)
                    kprintf("[syserr] pid %d t%d %lu/%s(%lx, %lx, %lx, %lx, %lx, %lx) = -%d\n",
                            app_current_pid(), task_current_id(),
                            (unsigned long)nr_, lx_syscall_name(nr_),
                            r->rdi, r->rsi, r->rdx, r->r10, r->r8, r->r9, e);
                if (e == LX_EBADF && (long)r->rdi >= 0 && (long)r->rdi < 4096)
                    kprintf("[syserr]   ...fd %ld is type %d (open=%d)\n",
                            (long)r->rdi, app_fd_type((int)r->rdi), app_fd_is_open((int)r->rdi));
            }
        }
      }
    }
    app_deliver_pending(r);
}

#define LX_AT_PHDR    3
#define LX_AT_PHENT   4
#define LX_AT_PHNUM   5
#define LX_AT_BASE    7
#define LX_AT_FLAGS   8
#define LX_AT_HWCAP  16
#define LX_AT_RANDOM 25
#define LX_AT_EXECFN 31

struct lx_stack_info {
    uint64_t phdr, entry, base;
    uint16_t phent, phnum;
};

static uint64_t sp_push(uint64_t sp, const void *src, uint64_t n) {
    sp -= n;
    for (uint64_t i = 0; i < n; i++) ((uint8_t *)sp)[i] = ((const uint8_t *)src)[i];
    return sp;
}
static uint64_t sp_str(uint64_t sp, const char *s, uint64_t *out_addr) {
    uint64_t n = 0; while (s[n]) n++;
    sp = sp_push(sp, s, n + 1);
    *out_addr = sp;
    return sp;
}

uint64_t lx_build_stack(uint64_t stack_top, uint64_t stack_bottom,
                        const char *const *argv, const char *const *envp,
                        const struct lx_stack_info *si) {
    uint64_t sp = stack_top & ~(uint64_t)15;
#define LX_STACK_ARGS 512
    uint64_t argp[LX_STACK_ARGS], envpp[LX_STACK_ARGS];
    int argc = 0, envc = 0;

    for (; argv && argv[argc] && argc < LX_STACK_ARGS; argc++) { }
    for (; envp && envp[envc] && envc < LX_STACK_ARGS; envc++) { }
    if (argc == LX_STACK_ARGS && argv[argc])
        kprintf("[linuxabi] initial stack: argv TRUNCATED at %d\n", LX_STACK_ARGS);
    for (int i = argc - 1; i >= 0; i--) sp = sp_str(sp, argv[i], &argp[i]);
    for (int i = envc - 1; i >= 0; i--) sp = sp_str(sp, envp[i], &envpp[i]);

    uint64_t execfn = argc > 0 ? argp[0] : 0;

    uint8_t rnd[16];
    for (int i = 0; i < 16; i++) rnd[i] = (uint8_t)(timer_ms() * 31u + i * 131u + 7u);
    uint64_t rnd_addr;
    sp = sp_push(sp, rnd, sizeof rnd);
    rnd_addr = sp;

    uint64_t aux[2 * 24]; int na = 0;
#define AUX(t, v) do { aux[na++] = (uint64_t)(t); aux[na++] = (uint64_t)(v); } while (0)
    AUX(LX_AT_PHDR,   si->phdr);
    AUX(LX_AT_PHENT,  si->phent);
    AUX(LX_AT_PHNUM,  si->phnum);
    AUX(LX_AT_BASE,   si->base);
    AUX(AT_ENTRY,     si->entry);
    AUX(AT_PAGESZ,    4096);
    AUX(LX_AT_RANDOM, rnd_addr);
    AUX(LX_AT_HWCAP,  0);
    AUX(AT_CLKTCK,    100);
    AUX(AT_UID,       0);
    AUX(AT_EUID,      0);
    AUX(AT_GID,       0);
    AUX(AT_EGID,      0);
    AUX(AT_SECURE,    0);
    AUX(LX_AT_FLAGS,  0);
    AUX(LX_AT_EXECFN, execfn);
    AUX(AT_NULL,      0);
#undef AUX

    uint64_t words = 1
                   + (uint64_t)argc + 1
                   + (uint64_t)envc + 1
                   + (uint64_t)na;
    uint64_t need = words * 8;
    if (sp < stack_bottom + need + 16) return 0;
    uint64_t p = (sp - need) & ~(uint64_t)15;

    uint64_t *w = (uint64_t *)p;
    uint64_t k = 0;
    w[k++] = (uint64_t)argc;
    for (int i = 0; i < argc; i++) w[k++] = argp[i];
    w[k++] = 0;
    for (int i = 0; i < envc; i++) w[k++] = envpp[i];
    w[k++] = 0;
    for (int i = 0; i < na; i++) w[k++] = aux[i];
    if (k != words) {
        kprintf("[linuxabi] BUG: stack words %lu != written %lu\n", words, k);
        return 0;
    }
    return p;
}

uint64_t lx_spawn_stack_dyn(const void *image, uint64_t base, uint64_t entry,
                            uint64_t interp_base,
                            uint64_t stack_top, uint64_t stack_bottom,
                            const char *const *argv, const char *const *envp) {
    const uint8_t *e = (const uint8_t *)image;
    uint64_t phoff   = *(const uint64_t *)(e + 32);
    uint16_t phent   = *(const uint16_t *)(e + 54);
    uint16_t phnum   = *(const uint16_t *)(e + 56);

    uint64_t phdr_va = phoff;
    for (uint16_t i = 0; i < phnum; i++) {
        const uint8_t *ph = e + phoff + (uint64_t)i * phent;
        if (*(const uint32_t *)(ph + 0) != 1) continue;
        uint64_t p_off = *(const uint64_t *)(ph + 8);
        uint64_t p_va  = *(const uint64_t *)(ph + 16);
        uint64_t p_fsz = *(const uint64_t *)(ph + 32);
        if (phoff >= p_off && phoff < p_off + p_fsz) { phdr_va = p_va + (phoff - p_off); break; }
    }
    struct lx_stack_info si = {
        .phdr = base + phdr_va, .entry = entry,
        .base = interp_base ? interp_base : base,
        .phent = phent, .phnum = phnum,
    };
    return lx_build_stack(stack_top, stack_bottom, argv, envp, &si);
}

uint64_t lx_spawn_stack(const void *image, uint64_t base, uint64_t entry,
                        uint64_t stack_top, uint64_t stack_bottom,
                        const char *const *argv, const char *const *envp) {
    return lx_spawn_stack_dyn(image, base, entry, 0, stack_top, stack_bottom, argv, envp);
}
