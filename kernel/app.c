#include "app.h"
#include "flock.h"
#include "drm.h"
#include "virtio_gpu.h"
#include "inotify.h"
#include "net.h"
#include "pty.h"
#include "pipe.h"
#include "fifo.h"
#include "bpf.h"
#include "task.h"
#include "smp.h"
#include "timer.h"
#include "interrupts.h"
#include "gdt.h"
#include "vmm.h"
#include "unixsock.h"
#include "mbox.h"
#include "mqueue.h"
#include "sem.h"
#include "sysvipc.h"
#include "pmm.h"
#include "vdso.h"
#include "elf.h"
#include "linuxabi.h"
#include "measure.h"
#include "fb.h"
#include "font.h"
#include "string.h"
#include "random.h"
#include "vfs.h"
#include "kheap.h"
#include "tmpfs.h"
#include "swap.h"
#include "shm.h"
#include "syscall.h"
#include "rtc.h"
#include "robust.h"
#include "complete.h"
#include "console.h"
#include "desktop.h"
#include <stdint.h>

#define APP_COLS_MAX 160
#define APP_ROWS_MAX 56
#define APP_DEF_COLS 80
#define APP_DEF_ROWS 24
#define APP_MIN_COLS 24
#define APP_MIN_ROWS 6
#define SB_ROWS  72
#define IQ_SIZE  128
#define MAX_APPS 32
#define HIST_N   32
#define CLIP_MAX 2048

struct altscreen {
    char    grid[APP_ROWS_MAX][APP_COLS_MAX];
    uint8_t gcol[APP_ROWS_MAX][APP_COLS_MAX];
    uint8_t gbg[APP_ROWS_MAX][APP_COLS_MAX];
    int     cx, cy;
    uint8_t curcol, curbg, bold, inv;
    int     sr_top, sr_bot;
    int     sb_count, view;
};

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
#define APP_MAXVMA 4096
#define HUGE_SIZE  0x200000ull
#define vma_full(a) (vma_pick_slot(a) < 0)
#define vma_has_offset(v) ((v).file_backed || (v).mfd >= 0)
#define VMA_NEW(a, slot) do { uint64_t _vf = vma_alloc_lock(a);                                          \
                        (slot) = vma_pick_slot(a);                                                 \
                        if ((slot) < 0) (slot) = 0; \
                        for (unsigned _b = 0; _b < sizeof (a)->vma[0]; _b++) ((char *)&(a)->vma[(slot)])[_b] = 0; \
                        (a)->vma[(slot)].oline = (unsigned short)__LINE__; \
                        (a)->vma[(slot)].fidx = -1; (a)->vma[(slot)].mfd = -1;                     \
                        (a)->vma[(slot)].prot = VMA_PROT_READ | VMA_PROT_WRITE;                    \
                        (a)->vma[(slot)].len = 1; \
                        if ((slot) >= (a)->nvma) (a)->nvma = (slot) + 1;                           \
                        vma_alloc_unlock(a, _vf); } while (0)

#define VMA_PROT_READ  0x1
#define VMA_PROT_WRITE 0x2
#define VMA_PROT_EXEC  0x4
    struct { uint64_t start, len; int sealed, uffd, file_backed, locked, huge, shared; uint64_t foff; short fidx; short mfd; uint8_t prot; uint64_t fvalid; unsigned short oline; } vma[APP_MAXVMA];
    int      nvma;
    volatile int vma_lk;
    struct app *out_to;
    int      cr3_borrowed;
    int      vfork_parent;
    volatile int vfork_waiting;
    unsigned long lxcalls;
    unsigned long lxcalls_seen; int stall_ticks, stall_told;
    int      out_announced;
    void    *vma_owner;
    int      vma_depth;
    uint64_t mmap_next;
    int      mlock_future;
    uint64_t aslr_mmap_base;
    uint64_t minflt, majflt;
    int      cwd_synth; char cwd_sub[128]; uint32_t cwd_fat;
    uint64_t last_fault_page, last_fault_err;
    int      fault_repeat;
    char     cwd_path[160];
#define APP_NSIG 65
#define APP_SIG_IGN 1ull
    uint64_t sig_handler[APP_NSIG];
    uint32_t sig_flags[APP_NSIG];
    uint64_t sig_samask[APP_NSIG];
    uint64_t sig_restorer;
    struct registers sig_saved;
    uint64_t sig_uctx;
    int      sig_in;
    volatile uint64_t pending_sigs;
    volatile uint64_t sig_blocked;
    int      sigfd_armed;
    uint64_t sigfd_mask;
#define APP_SIGQ_MAX 32
    struct { int signo, code; uint64_t value; } sigq[APP_SIGQ_MAX];
    int      sigq_n;
    uint64_t fork_sig_blocked;
    uint64_t sig_q_value;
    int      sig_q_code;
    uint64_t sig_fault_addr;
    int      sig_fault_code, sig_fault_valid;
    int      lxabi;
    int      unmapped_told;
    uint64_t sig_alt_base, sig_alt_size;
    uint64_t alarm_interval, alarm_next;
#define APP_NPTIMER 8
    struct { int used; int signo; uint64_t value; uint64_t next_ms, interval_ms; } ptimer[APP_NPTIMER];
    int      traced;
    uint32_t *gfx;
    int       gfx_w, gfx_h;
    int       rawkb;
    volatile unsigned short rawiq[64];
    volatile int rqh, rqt;
    volatile int ms_x, ms_y, ms_btn;
    volatile int ms_dx, ms_dy;
    char     grid[APP_ROWS_MAX][APP_COLS_MAX];
    uint8_t  gcol[APP_ROWS_MAX][APP_COLS_MAX];
    uint8_t  gbg[APP_ROWS_MAX][APP_COLS_MAX];
    int      cols, rows;
    uint8_t  curcol;
    uint8_t  curbg;
    uint8_t  sgr_bold, sgr_inv;
    uint8_t  esc;
    uint8_t  csilen;
    char     csi[64];
    char     csipriv;
    uint8_t  wrap_pend;
    uint8_t  no_wrap;
    uint8_t  bracket_paste;
    int      sr_top, sr_bot;
    int      sv_cx, sv_cy;
    uint8_t  sv_col, sv_bg, sv_bold, sv_inv, sv_valid;
    struct altscreen *alt;
    uint8_t  alt_on;
    uint8_t  u8need;
    unsigned long u8cp;
    char     keyseq[8];
    uint8_t  keyseq_n, keyseq_i;
    int      cx, cy;
    char     sb[SB_ROWS][APP_COLS_MAX];
    uint8_t  sbcol[SB_ROWS][APP_COLS_MAX];
    int      sb_count;
    int      view;
    char     iq[IQ_SIZE];
    volatile int ih, it;
    volatile int exited;
    volatile int kill;
    int      oom_adj;
    char     hist[HIST_N][96];
    int      hist_n, hist_pos;
    volatile int gdirty;
    int      caret_off;
    uint32_t tio_iflag, tio_oflag, tio_cflag, tio_lflag;
    uint8_t  tio_cc[19];
    int      tio_valid;
    int      sel_on;
    int      sel_r0, sel_c0;
    int      sel_r1, sel_c1;
    char     pastebuf[CLIP_MAX];
    volatile int paste_len, paste_pos;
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
#define APP_NFD 1024
    uint64_t cowq[64];
    int      ncowq;
    struct fdent { uint8_t used, type, write_end; int obj; char path[256]; long off; uint8_t cloexec; uint8_t nonblock; uint8_t peer_ip[4]; uint16_t peer_port; uint8_t epwatch; int sndbuf, rcvbuf; uint32_t sockflags; } fd[APP_NFD];
    struct bpf_insn seccomp_prog[BPF_MAXINSN];
    int      seccomp_n;
};

unsigned long g_readahead_pages;
int g_net_trace;
static unsigned long g_net_calls;
static struct app apps[MAX_APPS];
static long file_off(struct app *a, int fd);
static void ofd_ref(int h);
static void ofd_unref(int h);
void app_cow_quarantine_flush(struct app *a);
static int app_msync_of(struct app *a, uint64_t addr, uint64_t len);

int g_vma_audit;

void vma_published(struct app *a, int slot) {
    if (!a || slot < 0 || slot >= APP_MAXVMA) return;
    uint64_t s0 = a->vma[slot].start, e0 = s0 + a->vma[slot].len;
    if (!a->vma[slot].len) return;
    for (int i = 0; i < a->nvma; i++) {
        if (i == slot || !a->vma[i].len) continue;
        uint64_t s1 = a->vma[i].start, e1 = s1 + a->vma[i].len;
        if (s0 < e1 && s1 < e0) {
            static int shown;
            if (++shown <= 8)
                kprintf("[vmarace] ** OVERLAP: vma[%d] %lx+%lx (app.c:%u) and vma[%d] %lx+%lx "
                        "(app.c:%u) -- two allocations share an address **\n",
                        slot, (unsigned long)s0, (unsigned long)a->vma[slot].len,
                        (unsigned)a->vma[slot].oline,
                        i, (unsigned long)s1, (unsigned long)a->vma[i].len,
                        (unsigned)a->vma[i].oline);
            return;
        }
    }
}
static void vma_audit(struct app *a, const char *why) {
    if (!g_vma_audit || !a) return;
    for (int i = 0; i < a->nvma; i++) {
        if (!a->vma[i].len) continue;
        uint64_t s1 = a->vma[i].start, e1 = s1 + a->vma[i].len;
        if (e1 <= s1) { kprintf("[vma] AUDIT %s: vma[%d] %lx len %lx is degenerate\n", why, i, s1, a->vma[i].len); continue; }
        for (int j = i + 1; j < a->nvma; j++) {
            if (!a->vma[j].len) continue;
            uint64_t s2 = a->vma[j].start, e2 = s2 + a->vma[j].len;
            if (s1 < e2 && s2 < e1)
                kprintf("[vma] AUDIT %s: OVERLAP vma[%d] %lx-%lx and vma[%d] %lx-%lx\n",
                        why, i, s1, e1, j, s2, e2);
        }
    }
}

static inline int vma_pick_slot(struct app *a) {
    for (int i = 0; i < a->nvma; i++) if (!a->vma[i].len) return i;
    return a->nvma < APP_MAXVMA ? a->nvma : -1;
}

static int next_pid = 100;
static volatile int g_app_slot_lk;
static uint8_t g_app_slot_claimed[MAX_APPS];
static struct app *app_slot_claim(void) {
    uint64_t f;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    while (__atomic_exchange_n(&g_app_slot_lk, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    struct app *a = 0;
    for (int i = 0; i < MAX_APPS; i++)
        if (!apps[i].used && !g_app_slot_claimed[i]) { g_app_slot_claimed[i] = 1; a = &apps[i]; break; }
    __atomic_store_n(&g_app_slot_lk, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
    return a;
}
static void app_slot_publish(struct app *a) {
    __atomic_store_n(&g_app_slot_claimed[a - apps], 0, __ATOMIC_RELEASE);
}
static int app_new_pid(void) { return __atomic_fetch_add(&next_pid, 1, __ATOMIC_RELAXED); }
static int fg_pgid;
int app_oom_kill(void);

struct app;
static inline uint64_t vma_lock(struct app *a);
static inline void vma_unlock(struct app *a, uint64_t f);

static volatile int app_wake_lock;
static inline uint64_t irq_save(void) {
    uint64_t f;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    while (__atomic_exchange_n(&app_wake_lock, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    return f;
}
static inline void irq_restore(uint64_t f) {
    __atomic_store_n(&app_wake_lock, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
}

static inline uint64_t vma_alloc_lock(struct app *a) {
    uint64_t f;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    if (a) while (__atomic_exchange_n(&a->vma_lk, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    return f;
}
static inline void vma_alloc_unlock(struct app *a, uint64_t f) {
    if (a) __atomic_store_n(&a->vma_lk, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
}

static inline uint64_t vma_lock(struct app *a) {
    (void)a;
    uint64_t f;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    return f;
}
static inline void vma_unlock(struct app *a, uint64_t f) {
    (void)a;
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
}

static struct {
    int        active;
    struct app *owner;
    uint64_t   cr3;
    volatile int      pending;
    volatile uint64_t addr;
    task_t    *faulter;
    task_t    *monitor;
    int        monitor_waiting;
} g_uffd;
static char g_pend_arg[128];
#define LX_PEND_ARGS   28
#define LX_PEND_ARGLEN 1024
static char g_pend_lxargs[LX_PEND_ARGS][LX_PEND_ARGLEN];
static void app_stop_siblings(struct app *a);
static int  g_pend_lxargc;
#define LX_PEND_ENV 16
static const char *g_pend_env_extra[LX_PEND_ENV];
static struct app *g_pend_out_to;
static int         g_pend_parent;
static int  g_last_spawn_pid;
static char g_pend_mappath[VFS_PATH_MAX];
static int  lx_stage_interp(const char *path);
static void lx_drop_interp(void);
static uint64_t g_pend_mapsize;
static int  g_have_pend;
static int      g_pend_jail;
static uint32_t g_jail_promises;
static char     g_jail_path[64];
static volatile int g_pend_linux;
static char         g_pend_lxpath[256];
static char         g_pend_lxcwd[VFS_PATH_MAX];
static void        *g_pend_interp; static unsigned long g_pend_interp_sz;

static const uint32_t app_palette[16] = {
    0x33FF66, 0xEAEAEA, 0xFF5555, 0xFFE048, 0x44E0FF, 0xFF6CE0, 0x6E9CFF, 0xFF9A3C,
    0x9098A0, 0xB6FF4A, 0x2FE0C0, 0xB98CFF, 0xE8C040, 0xFF7A5C, 0x40C0FF, 0x6CFFB0,
};

struct pendent { struct app *a; int pid; };
static struct pendent pending[MAX_APPS];
static int pend_h, pend_t;

static void pend_reclaim(void) {
    int rd = pend_t, wr = pend_t, dead = 0;
    while (rd != pend_h) {
        struct app *a = pending[rd].a;
        if (a && a->used && a->pid == pending[rd].pid) {
            if (wr != rd) pending[wr] = pending[rd];
            wr = (wr + 1) % MAX_APPS;
        } else dead++;
        rd = (rd + 1) % MAX_APPS;
    }
    pend_h = wr;
    if (dead) kprintf("[app] window queue: reclaimed %d entr%s for processes that had exited\n",
                      dead, dead == 1 ? "y" : "ies");
}

int app_pendq_selftest(void);

static int pend_push(struct app *a) {
    int n = (pend_h + 1) % MAX_APPS;
    if (n == pend_t) { pend_reclaim(); n = (pend_h + 1) % MAX_APPS; }
    if (n == pend_t) {
        kprintf("[app] window queue FULL of live apps: '%s' (pid %d) will not get a window\n",
                a->title ? a->title : "?", a->pid);
        return 0;
    }
    pending[pend_h].a = a; pending[pend_h].pid = a->pid; pend_h = n;
    return 1;
}

extern char shell_elf_start[], clock_elf_start[], calc_elf_start[], snake_elf_start[],
            editor_elf_start[], g2048_elf_start[], life_elf_start[], tetris_elf_start[],
            breakout_elf_start[], mines_elf_start[], sudoku_elf_start[], calendar_elf_start[],
            timer_elf_start[],
            mandel_elf_start[], piano_elf_start[], maze_elf_start[], adv_elf_start[],
            matrix_elf_start[], paint_elf_start[], hangman_elf_start[], jukebox_elf_start[],
            ttt_elf_start[], bj_elf_start[], typing_elf_start[], simon_elf_start[],
            c4_elf_start[], wordle_elf_start[], pietest_elf_start[], gfxdemo_elf_start[],
            scene3d_elf_start[], terrain_elf_start[], demoscene_elf_start[], doom_elf_start[],
            quake_elf_start[], nes_elf_start[], reversi_elf_start[], lights_elf_start[],
            fifteen_elf_start[], mastermind_elf_start[], pong_elf_start[], halflife_elf_start[],
            memory_elf_start[], sokoban_elf_start[], battleship_elf_start[], pig_elf_start[],
            raycast_elf_start[], tron_elf_start[], spaceinv_elf_start[], asteroids_elf_start[],
            flappy_elf_start[], gb_elf_start[], lander_elf_start[], yahtzee_elf_start[],
            checkers_elf_start[], gomoku_elf_start[], frogger_elf_start[],
            chess_elf_start[], vpoker_elf_start[], mancala_elf_start[],
            dotsbox_elf_start[], missile_elf_start[], pacman_elf_start[],
            solitaire_elf_start[], gems_elf_start[], columns_elf_start[], freecell_elf_start[],
            spider_elf_start[], sandbox_elf_start[], forth_elf_start[], cc_elf_start[], crash_elf_start[], futex_elf_start[], nettcp_elf_start[], crashinfo_elf_start[], forktest_elf_start[], execdemo_elf_start[], nstest_elf_start[], steptest_elf_start[], scnotify_elf_start[], fswaittest_elf_start[], sigfdtest_elf_start[], bpftest_elf_start[], fantest_elf_start[], iouringtest_elf_start[], msealtest_elf_start[], httpd_elf_start[], uffdtest_elf_start[], mmapfile_elf_start[], threads_elf_start[], robustfutex_elf_start[], overlay_elf_start[], pcwd_elf_start[], hexedit_elf_start[], aclock_elf_start[], sysgraph_elf_start[], taskman_elf_start[], gcal_elf_start[], gauges_elf_start[], gsw_elf_start[], bclock_elf_start[], gfont_elf_start[], gtimer_elf_start[], imgview_elf_start[], gcalc_elf_start[], gcolor_elf_start[], gfire_elf_start[], gmetro_elf_start[], gconv_elf_start[], gbase_elf_start[], gpass_elf_start[], gclip_elf_start[], gtodo_elf_start[], gseq_elf_start[], jsrun_elf_start[], imgdec_elf_start[], httpget_elf_start[], webview_elf_start[], sheet_elf_start[], plot_elf_start[], gpaint_elf_start[], gjson_elf_start[], gregex_elf_start[], gdiff_elf_start[], garc_elf_start[], ghash_elf_start[];
static const struct { const char *name; char *elf; const char *title; } progs[] = {
    { "shell",  shell_elf_start,  "Shell"  },
    { "clock",  clock_elf_start,  "Clock"  },
    { "calc",   calc_elf_start,   "Calc"   },
    { "snake",  snake_elf_start,  "Snake"  },
    { "editor", editor_elf_start, "Editor" },
    { "2048",   g2048_elf_start,  "2048"   },
    { "life",   life_elf_start,   "Life"   },
    { "tetris", tetris_elf_start, "Tetris" },
    { "breakout", breakout_elf_start, "Breakout" },
    { "mines",  mines_elf_start,  "Mines"  },
    { "sudoku", sudoku_elf_start, "Sudoku" },
    { "calendar", calendar_elf_start, "Calendar" },
    { "timer",  timer_elf_start,  "Timer" },
    { "mandel", mandel_elf_start, "Mandelbrot" },
    { "piano",  piano_elf_start,  "Piano" },
    { "maze",   maze_elf_start,   "Maze" },
    { "adv",    adv_elf_start,    "Adventure" },
    { "matrix", matrix_elf_start, "Matrix" },
    { "paint",  paint_elf_start,  "Paint" },
    { "hangman", hangman_elf_start, "Hangman" },
    { "jukebox", jukebox_elf_start, "Jukebox" },
    { "ttt",    ttt_elf_start,    "Tic-Tac-Toe" },
    { "bj",     bj_elf_start,     "Blackjack" },
    { "typing", typing_elf_start, "Typing Test" },
    { "simon",  simon_elf_start,  "Simon" },
    { "c4",     c4_elf_start,     "Connect Four" },
    { "wordle", wordle_elf_start, "Wordle" },
    { "pietest", pietest_elf_start, "PIE Test" },
    { "gfxdemo", gfxdemo_elf_start, "Graphics Demo" },
    { "scene3d", scene3d_elf_start, "3D Engine" },
    { "terrain", terrain_elf_start, "Terrain" },
    { "demoscene", demoscene_elf_start, "Demoscene" },
    { "doom",   doom_elf_start,   "DOOM" },
    { "quake",  quake_elf_start,  "Quake" },
    { "nes",    nes_elf_start,    "NES" },
    { "reversi", reversi_elf_start, "Reversi" },
    { "lights", lights_elf_start, "Lights Out" },
    { "fifteen", fifteen_elf_start, "15 Puzzle" },
    { "mastermind", mastermind_elf_start, "Mastermind" },
    { "pong",   pong_elf_start,   "Pong" },
    { "halflife", halflife_elf_start, "Half-Life" },
    { "memory", memory_elf_start, "Memory" },
    { "sokoban", sokoban_elf_start, "Sokoban" },
    { "battleship", battleship_elf_start, "Battleship" },
    { "pig",    pig_elf_start,    "Pig" },
    { "raycast", raycast_elf_start, "Raycaster" },
    { "tron",   tron_elf_start,   "Tron" },
    { "spaceinv", spaceinv_elf_start, "Space Invaders" },
    { "asteroids", asteroids_elf_start, "Asteroids" },
    { "flappy", flappy_elf_start, "Flappy" },
    { "gb",     gb_elf_start,     "Game Boy" },
    { "lander", lander_elf_start, "Lunar Lander" },
    { "yahtzee", yahtzee_elf_start, "Yahtzee" },
    { "checkers", checkers_elf_start, "Checkers" },
    { "gomoku", gomoku_elf_start, "Gomoku" },
    { "frogger", frogger_elf_start, "Frogger" },
    { "chess", chess_elf_start, "Chess" },
    { "vpoker", vpoker_elf_start, "Video Poker" },
    { "mancala", mancala_elf_start, "Mancala" },
    { "dotsbox", dotsbox_elf_start, "Dots and Boxes" },
    { "missile", missile_elf_start, "Missile Command" },
    { "pacman", pacman_elf_start, "Pac-Man" },
    { "solitaire", solitaire_elf_start, "Solitaire" },
    { "gems",   gems_elf_start,   "Gems" },
    { "columns", columns_elf_start, "Columns" },
    { "freecell", freecell_elf_start, "FreeCell" },
    { "spider", spider_elf_start, "Spider" },
    { "sandbox", sandbox_elf_start, "Sandbox (pledge demo)" },
    { "forth", forth_elf_start, "Forth" },
    { "hexedit", hexedit_elf_start, "Hex Editor" },
    { "sheet", sheet_elf_start, "Spreadsheet" },
    { "plot", plot_elf_start, "Graphing Calculator" },
    { "gpaint", gpaint_elf_start, "Paint" },
    { "gjson", gjson_elf_start, "JSON Viewer" },
    { "gregex", gregex_elf_start, "Regex Tester" },
    { "gdiff", gdiff_elf_start, "Diff Viewer" },
    { "garc", garc_elf_start, "Archive Browser" },
    { "ghash", ghash_elf_start, "Hash / Checksum" },
    { "aclock", aclock_elf_start, "Analog Clock" },
    { "sysgraph", sysgraph_elf_start, "System Monitor" },
    { "taskman", taskman_elf_start, "Task Manager" },
    { "gcal", gcal_elf_start, "Calendar (gfx)" },
    { "gauges", gauges_elf_start, "Gauges" },
    { "gsw", gsw_elf_start, "Stopwatch" },
    { "bclock", bclock_elf_start, "Binary Clock" },
    { "gfont", gfont_elf_start, "Char Map" },
    { "gtimer", gtimer_elf_start, "Countdown" },
    { "imgview", imgview_elf_start, "Image Viewer" },
    { "jsrun", jsrun_elf_start, "JS (ring 3)" },
    { "imgdec", imgdec_elf_start, "Image decode (ring 3)" },
    { "httpget", httpget_elf_start, "HTTPS fetch (ring 3)" },
    { "webview", webview_elf_start, "Browser (ring 3)" },
    { "gcalc", gcalc_elf_start, "Calculator" },
    { "gcolor", gcolor_elf_start, "Colour Picker" },
    { "gfire", gfire_elf_start, "Fireworks" },
    { "gmetro", gmetro_elf_start, "Metronome" },
    { "gconv", gconv_elf_start, "Unit Convert" },
    { "gbase", gbase_elf_start, "Base Convert" },
    { "gpass", gpass_elf_start, "Password Gen" },
    { "gclip", gclip_elf_start, "Clipboard" },
    { "gtodo", gtodo_elf_start, "To-Do" },
    { "gseq", gseq_elf_start, "Sequencer" },
    { "cc", cc_elf_start, "C Compiler" },
    { "crash", crash_elf_start, "Crash (core-dump demo)" },
    { "futex", futex_elf_start, "Futex demo" },
    { "nettcp", nettcp_elf_start, "TCP-over-files demo" },
    { "crashinfo", crashinfo_elf_start, "Core-dump reader" },
    { "forktest", forktest_elf_start, "COW fork demo" },
    { "execdemo", execdemo_elf_start, "fork+exec demo" },
    { "nstest", nstest_elf_start, "mount-namespace demo" },
    { "steptest", steptest_elf_start, "single-step demo" },
    { "scnotify", scnotify_elf_start, "syscall-supervisor demo" },
    { "fswaittest", fswaittest_elf_start, "fswait multi-wait demo" },
    { "sigfdtest", sigfdtest_elf_start, "signalfd demo" },
    { "bpftest", bpftest_elf_start, "eBPF packet-filter demo" },
    { "fantest", fantest_elf_start, "userspace-FS demo" },
    { "iouringtest", iouringtest_elf_start, "io_uring batch demo" },
    { "msealtest", msealtest_elf_start, "mseal hardening demo" },
    { "httpd", httpd_elf_start, "in-guest HTTP server" },
    { "uffdtest", uffdtest_elf_start, "userfaultfd demo" },
    { "mmapfile", mmapfile_elf_start, "file-backed mmap demo" },
    { "threads", threads_elf_start, "kernel threads demo" },
    { "robustfutex", robustfutex_elf_start, "robust futex demo" },
    { "overlay", overlay_elf_start, "overlayfs demo" },
    { "pcwd", pcwd_elf_start, "per-process cwd demo" },
};
#define NPROGS (int)(sizeof(progs)/sizeof(progs[0]))

extern void enter_user(uint64_t entry, uint64_t ustack);
extern void iret_to_user(struct registers *r);

int app_cols(void) { return APP_DEF_COLS; }
int app_rows(void) { return APP_DEF_ROWS; }
int app_grid_cols(app_t *a) { return (a && a->cols) ? a->cols : APP_DEF_COLS; }
int app_grid_rows(app_t *a) { return (a && a->rows) ? a->rows : APP_DEF_ROWS; }
int app_is_gfx(app_t *a) { return a && a->gfx != 0; }
void app_set_grid(app_t *a, int cols, int rows) {
    if (!a) return;
    if (cols < APP_MIN_COLS) cols = APP_MIN_COLS; if (cols > APP_COLS_MAX) cols = APP_COLS_MAX;
    if (rows < APP_MIN_ROWS) rows = APP_MIN_ROWS; if (rows > APP_ROWS_MAX) rows = APP_ROWS_MAX;
    if (cols == a->cols && rows == a->rows) return;
    a->cols = cols; a->rows = rows;
    if (a->cx >= cols) a->cx = cols - 1;
    if (a->cy >= rows) a->cy = rows - 1;
    a->gdirty = 1;
}
const char *app_title(app_t *a) { return a->title; }
const char *app_cwd_str(app_t *a) { return (a && a->cwd_path[0]) ? a->cwd_path : "/"; }
const char *app_exe_str(app_t *a) { return (a && a->exe_path[0]) ? a->exe_path : "?"; }
const char *app_arg(app_t *a) { return a ? a->launch_arg : ""; }
void       *app_task(app_t *a) { return a ? (void *)a->task : 0; }
uint64_t    app_cr3(app_t *a) { return a ? a->cr3 : 0; }
uint64_t    app_heap_bytes(app_t *a) { return (a && a->heap_end) ? a->heap_end - UHEAP_BASE : 0; }
int         app_nfd_max(void)  { return APP_NFD; }
uint64_t    app_stack_bytes(void) { return (uint64_t)(USTACK_PAGES - 1) * PAGE_SIZE; }
int         app_proc_max(void) { return MAX_APPS; }
int         app_vma_count(app_t *a) { return a ? a->nvma : 0; }
int app_vma_info(app_t *ap, int i, uint64_t *start, uint64_t *len, int *prot) {
    struct app *a = (struct app *)ap;
    if (!a || i < 0 || i >= a->nvma) return -1;
    if (start) *start = a->vma[i].start;
    if (len)   *len   = a->vma[i].len;
    if (prot)  *prot  = a->vma[i].prot;
    return 0;
}
int         app_ppid(app_t *a)    { return a ? a->parent : 0; }
void        app_io_counts(app_t *a, uint64_t *rc, uint64_t *wc) { if (rc) *rc = a ? a->rchar : 0; if (wc) *wc = a ? a->wchar : 0; }
int         app_pgid_of(app_t *a) { return a ? a->pgid : 0; }
int         app_sid_of(app_t *a)  { return a ? a->sid : 0; }

static int maps_hex(char *b, int p, int max, uint64_t v) {
    char t[16]; int n = 0;
    if (v == 0) t[n++] = '0';
    while (v) { t[n++] = "0123456789abcdef"[v & 0xF]; v >>= 4; }
    if (p < max - 1) b[p++] = '0';
    if (p < max - 1) b[p++] = 'x';
    while (n > 0 && p < max - 1) b[p++] = t[--n];
    return p;
}
static int maps_str(char *b, int p, int max, const char *s) {
    while (*s && p < max - 1) b[p++] = *s++;
    return p;
}
static const char *vma_path(struct app *a, int i);
static int maps_hexraw(char *b, int p, int max, uint64_t v) {
    char t[16]; int n = 0;
    if (v == 0) t[n++] = '0';
    while (v) { t[n++] = "0123456789abcdef"[v & 0xF]; v >>= 4; }
    while (n > 0 && p < max - 1) b[p++] = t[--n];
    return p;
}
static int maps_line(char *b, int p, int max, uint64_t start, uint64_t end,
                     int prot, uint64_t foff, const char *path) {
    p = maps_hexraw(b, p, max, start);
    p = maps_str(b, p, max, "-");
    p = maps_hexraw(b, p, max, end);
    p = maps_str(b, p, max, " ");
    char perms[5];
    perms[0] = (prot & VMA_PROT_READ)  ? 'r' : '-';
    perms[1] = (prot & VMA_PROT_WRITE) ? 'w' : '-';
    perms[2] = (prot & VMA_PROT_EXEC)  ? 'x' : '-';
    perms[3] = 'p';
    perms[4] = 0;
    p = maps_str(b, p, max, perms);
    p = maps_str(b, p, max, " ");
    {   char t[17]; int n = 0; uint64_t v = foff;
        while (n < 16) { t[n++] = "0123456789abcdef"[v & 0xF]; v >>= 4; }
        int lead = 16; while (lead > 8 && t[lead - 1] == '0') lead--;
        while (lead > 0 && p < max - 1) b[p++] = t[--lead]; }
    p = maps_str(b, p, max, " 00:00 0 ");
    if (path && path[0]) { p = maps_str(b, p, max, "                 "); p = maps_str(b, p, max, path); }
    p = maps_str(b, p, max, "\n");
    return p;
}

int app_format_maps(app_t *a, char *b, int max) {
    if (!a || max <= 0) return 0;
    int p = 0;
    uint64_t stk_lo = USTACK_BASE + PAGE_SIZE;
    uint64_t stk_hi = USTACK_BASE + (uint64_t)USTACK_PAGES * PAGE_SIZE;
    if (a->heap_end > UHEAP_BASE)
        p = maps_line(b, p, max, UHEAP_BASE, a->heap_end,
                      VMA_PROT_READ | VMA_PROT_WRITE, 0, "[heap]");
    for (int i = 0; i < a->nvma; i++) {
        if (a->vma[i].start >= stk_lo && a->vma[i].start < stk_hi) continue;
        int prot = a->vma[i].prot;
        p = maps_line(b, p, max, a->vma[i].start, a->vma[i].start + a->vma[i].len,
                      prot, a->vma[i].foff,
                      a->vma[i].huge ? "[mmap-huge]" : vma_path((struct app *)a, i));
    }
    p = maps_line(b, p, max, stk_lo, stk_hi, VMA_PROT_READ | VMA_PROT_WRITE, 0, "[stack]");
    if (p < max) b[p] = 0;
    return p;
}

static int maps_dec(char *b, int p, int max, uint64_t v) {
    char t[24]; int n = 0;
    if (v == 0) t[n++] = '0';
    while (v) { t[n++] = (char)('0' + v % 10); v /= 10; }
    while (n > 0 && p < max - 1) b[p++] = t[--n];
    return p;
}
static int smaps_kv(char *b, int p, int max, const char *k, uint64_t kb) {
    p = maps_str(b, p, max, k); p = maps_str(b, p, max, " ");
    p = maps_dec(b, p, max, kb); p = maps_str(b, p, max, " kB\n");
    return p;
}
static int app_smaps_region(char *b, int p, int max, app_t *a, uint64_t start, uint64_t end, const char *label) {
    uint64_t rss = 0, pss_b = 0, dirty = 0, ref = 0, swap = 0;
    for (uint64_t va = start; va < end; va += PAGE_SIZE) {
        uint64_t pte = vmm_pte_in(a->cr3, va);
        if (pte & PTE_PRESENT) {
            rss++;
            if (pte & PTE_DIRTY)    dirty++;
            if (pte & PTE_ACCESSED) ref++;
            int rc = pmm_refcount(pte & PTE_ADDR_MASK);
            pss_b += (uint64_t)PAGE_SIZE / (uint64_t)(rc + 1);
        } else if (pte & PTE_SWAP) {
            swap++;
        }
    }
    p = maps_hex(b, p, max, start); p = maps_str(b, p, max, "-");
    p = maps_hex(b, p, max, end);   p = maps_str(b, p, max, " rw-p ");
    p = maps_str(b, p, max, label); p = maps_str(b, p, max, "\n");
    p = smaps_kv(b, p, max, "Rss:",        rss   * PAGE_SIZE / 1024);
    p = smaps_kv(b, p, max, "Pss:",        pss_b / 1024);
    p = smaps_kv(b, p, max, "Referenced:", ref   * PAGE_SIZE / 1024);
    p = smaps_kv(b, p, max, "Dirty:",      dirty * PAGE_SIZE / 1024);
    p = smaps_kv(b, p, max, "Swap:",       swap  * PAGE_SIZE / 1024);
    return p;
}
int app_format_fds(app_t *a, char *b, int max) {
    if (!a || max <= 0) return 0;
    int p = 0;
    for (int i = 0; i < APP_NFD; i++) {
        if (!a->fd[i].used) continue;
        p = maps_dec(b, p, max, (uint64_t)i); p = maps_str(b, p, max, ": ");
        if (a->fd[i].type == 1) {
            p = maps_str(b, p, max, a->fd[i].write_end ? "pipe [write] #" : "pipe [read] #");
            p = maps_dec(b, p, max, (uint64_t)a->fd[i].obj);
        } else if (a->fd[i].type == 2) {
            p = maps_str(b, p, max, "file ");
            p = maps_str(b, p, max, a->fd[i].path);
            p = maps_str(b, p, max, " @");
            p = maps_dec(b, p, max, (uint64_t)file_off(a, i));
        } else {
            p = maps_str(b, p, max, "?");
        }
        p = maps_str(b, p, max, "\n");
    }
    if (p == 0) p = maps_str(b, p, max, "(no open fds)\n");
    if (p < max) b[p] = 0;
    return p;
}
int app_format_smaps(app_t *a, char *b, int max) {
    if (!a || max <= 0) return 0;
    int p = 0;
    if (a->heap_end > UHEAP_BASE)
        p = app_smaps_region(b, p, max, a, UHEAP_BASE, a->heap_end, "[heap]");
    for (int i = 0; i < a->nvma; i++)
        p = app_smaps_region(b, p, max, a, a->vma[i].start, a->vma[i].start + a->vma[i].len,
                             a->vma[i].huge ? "[mmap-huge]" : (a->vma[i].file_backed ? "[mmap-file]" : (a->vma[i].locked ? "[mmap-locked]" : "[mmap]")));
    if (p < max) b[p] = 0;
    return p;
}

static int app_pagemap_region(char *b, int p, int max, app_t *a, uint64_t start, uint64_t end, const char *label) {
    p = maps_hex(b, p, max, start); p = maps_str(b, p, max, "-");
    p = maps_hex(b, p, max, end);   p = maps_str(b, p, max, " ");
    p = maps_str(b, p, max, label); p = maps_str(b, p, max, "\n");
    for (uint64_t va = start; va < end && p < max - 80; va += PAGE_SIZE) {
        uint64_t pte = vmm_pte_in(a->cr3, va);
        if (pte & PTE_PRESENT) {
            p = maps_str(b, p, max, "  ");  p = maps_hex(b, p, max, va);
            p = maps_str(b, p, max, " pfn=");
            p = maps_hex(b, p, max, (pte & PTE_ADDR_MASK) >> 12);
            p = maps_str(b, p, max, " ");
            if (pte & PTE_COW)      p = maps_str(b, p, max, "C");
            if (pte & PTE_DIRTY)    p = maps_str(b, p, max, "D");
            if (pte & PTE_ACCESSED) p = maps_str(b, p, max, "A");
            p = maps_str(b, p, max, "\n");
        } else if (pte & PTE_SWAP) {
            p = maps_str(b, p, max, "  ");  p = maps_hex(b, p, max, va);
            p = maps_str(b, p, max, " swap\n");
        }
    }
    return p;
}
int app_format_pagemap(app_t *a, char *b, int max) {
    if (!a || max <= 0) return 0;
    int p = 0;
    if (a->heap_end > UHEAP_BASE)
        p = app_pagemap_region(b, p, max, a, UHEAP_BASE, a->heap_end, "[heap]");
    for (int i = 0; i < a->nvma; i++)
        p = app_pagemap_region(b, p, max, a, a->vma[i].start, a->vma[i].start + a->vma[i].len,
                               a->vma[i].huge ? "[mmap-huge]" : (a->vma[i].file_backed ? "[mmap-file]" : (a->vma[i].locked ? "[mmap-locked]" : "[mmap]")));
    if (p < max) b[p] = 0;
    return p;
}

static struct app *cur(void) { return (struct app *)task_self()->proc; }

static void memfd_ref(int idx);
static void memfd_unref(int idx);

extern int unix_ep_conn(int ep);
#define NSCM_INFLIGHT 1024
#define SCM_SLOTS 128
static void epoll_ref(int idx);
static void epoll_unref(int idx);
struct scment { struct fdent fe; short next; };
static struct scment g_scmpool[NSCM_INFLIGHT];
static short g_scmfree = -1;
struct scmq { short head, tail; };
static struct scmq g_scm[SCM_SLOTS][2];
static volatile int g_scm_lock;
static inline uint64_t scm_lock_take(void) {
    uint64_t f; __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    while (__atomic_exchange_n(&g_scm_lock, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    return f;
}
static inline void scm_lock_give(uint64_t f) {
    __atomic_store_n(&g_scm_lock, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
}
static void scm_pool_init(void) {
    if (g_scmfree != -1) return;
    for (int i = 0; i < NSCM_INFLIGHT - 1; i++) g_scmpool[i].next = (short)(i + 1);
    g_scmpool[NSCM_INFLIGHT - 1].next = -1;
    g_scmfree = 0;
    for (int c = 0; c < SCM_SLOTS; c++) { g_scm[c][0].head = g_scm[c][0].tail = -1;
                                          g_scm[c][1].head = g_scm[c][1].tail = -1; }
}
static int scmq_empty(struct scmq *q) { return q->head < 0; }
static struct scmq *scm_out(int ep) {
    int ci = unix_ep_conn(ep); if (ci < 0 || ci >= SCM_SLOTS) return 0;
    return &g_scm[ci][ep & 1];
}
static struct scmq *scm_in(int ep) {
    int ci = unix_ep_conn(ep); if (ci < 0 || ci >= SCM_SLOTS) return 0;
    return &g_scm[ci][(ep & 1) ^ 1];
}
int app_scm_capacity(void) {
    uint64_t f = scm_lock_take();
    scm_pool_init();
    int n = 0;
    for (short i = g_scmfree; i >= 0; i = g_scmpool[i].next) if (++n >= 64) break;
    scm_lock_give(f);
    return n;
}

int app_scm_send(int ep, int fd) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    struct scmq *q = scm_out(ep); if (!q) return -1;
    uint64_t sfl = scm_lock_take();
    scm_pool_init();
    short e = g_scmfree;
    if (e < 0) { scm_lock_give(sfl); return -1; }
    g_scmfree = g_scmpool[e].next;
    g_scmpool[e].next = -1;
    g_scmpool[e].fe = a->fd[fd];
    g_scmpool[e].fe.cloexec = 0;
    switch (g_scmpool[e].fe.type) {
    case 1:  pipe_open_end(g_scmpool[e].fe.obj, g_scmpool[e].fe.write_end); break;
    case 3:  memfd_ref(g_scmpool[e].fe.obj); break;
    case 6:  epoll_ref(g_scmpool[e].fe.obj); break;
    case 8:  inotify_ref(g_scmpool[e].fe.obj); break;
    case 10: net_tcp_sock_ref(g_scmpool[e].fe.obj); break;
    case 12: if (g_scmpool[e].fe.obj >= 0) unix_ref(g_scmpool[e].fe.obj); break;
    case 11: pty_ref(g_scmpool[e].fe.obj); break;
    case 17: drm_node_ref(g_scmpool[e].fe.obj); break;
    case 2:  ofd_ref(g_scmpool[e].fe.obj); break;
    default: break;
    }
    if (q->tail < 0) { q->head = q->tail = e; }
    else { g_scmpool[q->tail].next = e; q->tail = e; }
    scm_lock_give(sfl);
    return 0;
}

static void fdt_take(void);
static void app_fd_claims_reset(struct app *a);
static void fdt_give(void);
static int  app_fd_claim(struct app *a);
static void app_fd_unclaim(struct app *a, int fd);
void app_fd_unclaim_mark(struct app *a, int fd);

int app_scm_recv(int ep) {
    struct app *a = cur(); if (!a) return -1;
    struct scmq *q = scm_in(ep); if (!q) return -1;
    int fd = -1;
    fd = app_fd_claim(a);
    if (fd < 0) return -1;
    uint64_t sfl = scm_lock_take();
    scm_pool_init();
    if (scmq_empty(q)) {
        scm_lock_give(sfl);
        app_fd_unclaim(a, fd);
        return -1;
    }
    short e = q->head;
    q->head = g_scmpool[e].next;
    if (q->head < 0) q->tail = -1;
    a->fd[fd] = g_scmpool[e].fe;
    g_scmpool[e].next = g_scmfree; g_scmfree = e;
    scm_lock_give(sfl);
    return fd;
}

void app_scm_drop_conn(int ci) {
    if (ci < 0 || ci >= SCM_SLOTS) return;
    struct { int obj; uint8_t type, write_end; } doomed[32]; int n = 0;
    uint64_t f = scm_lock_take();
    scm_pool_init();
    for (int side = 0; side < 2; side++) {
        struct scmq *q = &g_scm[ci][side];
        while (q->head >= 0 && n < 32) {
            short e = q->head;
            q->head = g_scmpool[e].next;
            doomed[n].obj        = g_scmpool[e].fe.obj;
            doomed[n].type       = g_scmpool[e].fe.type;
            doomed[n].write_end  = g_scmpool[e].fe.write_end;
            n++;
            g_scmpool[e].next = g_scmfree; g_scmfree = e;
        }
        if (q->head < 0) q->tail = -1;
    }
    scm_lock_give(f);
    for (int i = 0; i < n; i++) {
        switch (doomed[i].type) {
        case 1:  pipe_close_end(doomed[i].obj, doomed[i].write_end); break;
        case 3:  memfd_unref(doomed[i].obj); break;
        case 6:  epoll_unref(doomed[i].obj); break;
        case 8:  inotify_free(doomed[i].obj); break;
        case 10: net_tcp_sock_close(doomed[i].obj); break;
        case 12: if (doomed[i].obj >= 0) unix_close(doomed[i].obj); break;
        case 11: pty_close(doomed[i].obj); break;
        case 17: drm_close_node(doomed[i].obj); break;
        case 2:  ofd_unref(doomed[i].obj); break;
        default: break;
        }
    }
    if (n) kprintf("[scm] connection %d died with %d descriptor(s) still in flight; released them\n", ci, n);
}

int app_scm_peek(int ep) {
    struct scmq *q = scm_in(ep); if (!q) return -1;
    uint64_t f = scm_lock_take();
    scm_pool_init();
    int r = scmq_empty(q) ? -1 : 0;
    scm_lock_give(f);
    return r;
}

static void app_norm_abs(const char *in, char *out, int max) {
    int st[64], ln[64], nc = 0, i = 0;
    while (in[i]) {
        while (in[i] == '/') i++;
        if (!in[i]) break;
        int s = i; while (in[i] && in[i] != '/') i++;
        int len = i - s;
        if (len == 1 && in[s] == '.') continue;
        if (len == 2 && in[s] == '.' && in[s + 1] == '.') { if (nc > 0) nc--; continue; }
        if (nc < 64) { st[nc] = s; ln[nc] = len; nc++; }
    }
    int p = 0;
    if (nc == 0) { if (max > 1) { out[0] = '/'; out[1] = 0; } else if (max > 0) out[0] = 0; return; }
    for (int c = 0; c < nc; c++) { if (p < max - 1) out[p++] = '/'; for (int k = 0; k < ln[c] && p < max - 1; k++) out[p++] = in[st[c] + k]; }
    out[p] = 0;
}
void app_chdir_track(const char *rel) {
    struct app *a = cur(); if (!a || !rel) return;
    const char *base = a->cwd_path[0] ? a->cwd_path : "/";
    char joined[288]; int t = 0;
    if (rel[0] == '/') { for (int i = 0; rel[i] && t < 287; i++) joined[t++] = rel[i]; }
    else { for (int i = 0; base[i] && t < 287; i++) joined[t++] = base[i];
           if (t < 287) joined[t++] = '/';
           for (int i = 0; rel[i] && t < 287; i++) joined[t++] = rel[i]; }
    joined[t] = 0;
    app_norm_abs(joined, a->cwd_path, (int)sizeof a->cwd_path);
}
long app_getcwd(char *buf, unsigned long max) {
    struct app *a = cur(); if (!a || max == 0) return -1;
    const char *p = a->cwd_path[0] ? a->cwd_path : "/";
    unsigned long n = 0; while (p[n]) n++;
    if (n + 1 > max) return -1;
    for (unsigned long i = 0; i <= n; i++) buf[i] = p[i];
    return (long)n;
}
void app_io_account(int is_write, long n) {
    struct app *a = cur();
    if (a && n > 0) { if (is_write) a->wchar += (uint64_t)n; else a->rchar += (uint64_t)n; }
}

app_t *app_current(void) { return cur(); }
int  app_ns_id(app_t *a)        { return a ? a->ns_id : 0; }
void app_set_ns_id(app_t *a, int id) { if (a) a->ns_id = id; }
void app_self_faults(uint64_t *minflt, uint64_t *majflt) {
    app_t *a = cur();
    if (minflt) *minflt = a ? a->minflt : 0;
    if (majflt) *majflt = a ? a->majflt : 0;
}
void app_faults(app_t *a, uint64_t *minflt, uint64_t *majflt) {
    if (minflt) *minflt = a ? a->minflt : 0;
    if (majflt) *majflt = a ? a->majflt : 0;
}

void app_cwd_save(app_t *a, int synth, const char *sub, uint32_t fat) {
    if (!a) return;
    a->cwd_synth = synth; a->cwd_fat = fat;
    int i = 0; for (; sub[i] && i < 127; i++) a->cwd_sub[i] = sub[i]; a->cwd_sub[i] = 0;
}
void app_cwd_load(app_t *a, int *synth, char *sub, int submax, uint32_t *fat) {
    if (!a) { *synth = 0; sub[0] = 0; *fat = 0; return; }
    *synth = a->cwd_synth; *fat = a->cwd_fat;
    int i = 0; for (; a->cwd_sub[i] && i < submax - 1; i++) sub[i] = a->cwd_sub[i]; sub[i] = 0;
}

int app_pledge(app_t *a, uint32_t mask) {
    if (!a) return -1;
    if (a->pledged && (mask & ~a->promises)) return -1;
    a->promises = mask;
    a->pledged  = 1;
    return 0;
}
int      app_is_pledged(app_t *a) { return a && a->pledged; }
uint32_t app_promises(app_t *a)   { return a ? a->promises : 0; }

static const struct { const char *name; uint32_t bit; } pledge_tab[] = {
    {"stdio",PL_STDIO},{"rpath",PL_RPATH},{"wpath",PL_WPATH},{"inet",PL_INET},
    {"gfx",PL_GFX},{"proc",PL_PROC},{"vm",PL_VM},{"power",PL_POWER},{"thread",PL_THREAD},
};
#define PLEDGE_NTAB (int)(sizeof(pledge_tab)/sizeof(pledge_tab[0]))

int app_pledge_parse(const char *s, uint32_t *out) {
    uint32_t mask = 0;
    while (*s) {
        while (*s == ' ' || *s == '\t') s++;
        if (!*s) break;
        const char *w = s; int len = 0;
        while (s[len] && s[len] != ' ' && s[len] != '\t') len++;
        s += len;
        int matched = 0;
        for (int i = 0; i < PLEDGE_NTAB; i++) {
            const char *n = pledge_tab[i].name; int j = 0;
            while (j < len && n[j] && n[j] == w[j]) j++;
            if (j == len && n[j] == 0) { mask |= pledge_tab[i].bit; matched = 1; break; }
        }
        if (!matched) return -1;
    }
    *out = mask;
    return 0;
}

int app_pledge_format(uint32_t mask, char *buf, int max) {
    int p = 0;
    for (int i = 0; i < PLEDGE_NTAB; i++)
        if (mask & pledge_tab[i].bit) {
            if (p && p < max - 1) buf[p++] = ' ';
            const char *n = pledge_tab[i].name;
            while (*n && p < max - 1) buf[p++] = *n++;
        }
    if (p < max) buf[p] = 0;
    return p;
}

uint32_t app_unveil_parse(const char *s) {
    uint32_t b = 0;
    for (; s && *s; s++) {
        if (*s == 'r' || *s == 'R') b |= UV_R;
        else if (*s == 'w' || *s == 'W' || *s == 'c' || *s == 'C') b |= UV_W;
    }
    return b;
}

int app_unveil(app_t *a, const char *path, uint32_t perms) {
    if (!a) return -1;
    if (!path || !path[0]) { a->uv_locked = 1; a->uv_active = 1; return 0; }
    if (a->uv_locked || a->nuv >= APP_NUNVEIL) return -1;
    int i = 0; while (path[i] && i < (int)sizeof a->uv[0].path - 1) { a->uv[a->nuv].path[i] = path[i]; i++; }
    a->uv[a->nuv].path[i] = 0;
    a->uv[a->nuv].perms = (uint8_t)perms;
    a->nuv++;
    a->uv_active = 1;
    return 0;
}

static int uv_ci(char c) { return (c >= 'A' && c <= 'Z') ? c + 32 : c; }
static int uv_match(const char *prefix, const char *path) {
    int i = 0;
    while (prefix[i] && uv_ci(prefix[i]) == uv_ci(path[i])) i++;
    if (prefix[i] != 0) return 0;
    return path[i] == 0 || path[i] == '/';
}

int app_unveil_ok(app_t *a, const char *path, int need_write) {
    if (!a || !a->uv_active) return 1;
    for (int i = 0; i < a->nuv; i++)
        if (uv_match(a->uv[i].path, path) &&
            (need_write ? (a->uv[i].perms & UV_W) : (a->uv[i].perms & UV_R)))
            return 1;
    return 0;
}

static int sr_bottom(struct app *a) {
    return (a->sr_bot > 0 && a->sr_bot < a->rows) ? a->sr_bot : a->rows - 1;
}
static int sr_topr(struct app *a) {
    int t = (a->sr_top > 0 && a->sr_top < a->rows) ? a->sr_top : 0;
    return (t <= sr_bottom(a)) ? t : 0;
}
static int sr_is_full(struct app *a) { return sr_topr(a) == 0 && sr_bottom(a) == a->rows - 1; }

static void grid_blank_row(struct app *a, int r) {
    for (int c = 0; c < a->cols; c++) { a->grid[r][c] = ' '; a->gcol[r][c] = 0; a->gbg[r][c] = 0; }
}
static void grid_clear(struct app *a) {
    if (a->cols <= 0) { a->cols = APP_DEF_COLS; a->rows = APP_DEF_ROWS; }
    for (int r = 0; r < APP_ROWS_MAX; r++)
        for (int c = 0; c < APP_COLS_MAX; c++) { a->grid[r][c] = ' '; a->gcol[r][c] = 0; a->gbg[r][c] = 0; }
    a->cx = a->cy = 0;
    a->wrap_pend = 0;
    a->sb_count = 0; a->view = 0;
    a->gdirty = 1;
}
static void grid_scroll(struct app *a) {
    int top = sr_topr(a), bot = sr_bottom(a);
    if (sr_is_full(a) && !a->alt_on) {
        if (a->sb_count < SB_ROWS) {
            memcpy(a->sb[a->sb_count], a->grid[0], a->cols);
            memcpy(a->sbcol[a->sb_count], a->gcol[0], a->cols);
            a->sb_count++;
            if (a->view > 0 && a->view < a->sb_count) a->view++;
        } else {
            for (int r = 1; r < SB_ROWS; r++) {
                memcpy(a->sb[r-1], a->sb[r], a->cols);
                memcpy(a->sbcol[r-1], a->sbcol[r], a->cols);
            }
            memcpy(a->sb[SB_ROWS-1], a->grid[0], a->cols);
            memcpy(a->sbcol[SB_ROWS-1], a->gcol[0], a->cols);
        }
    }
    for (int r = top + 1; r <= bot; r++) {
        memcpy(a->grid[r-1], a->grid[r], a->cols);
        memcpy(a->gcol[r-1], a->gcol[r], a->cols);
        memcpy(a->gbg[r-1],  a->gbg[r],  a->cols);
    }
    grid_blank_row(a, bot);
    a->cy = bot;
}
static void grid_rscroll(struct app *a) {
    int top = sr_topr(a), bot = sr_bottom(a);
    for (int r = bot; r > top; r--) {
        memcpy(a->grid[r], a->grid[r-1], a->cols);
        memcpy(a->gcol[r], a->gcol[r-1], a->cols);
        memcpy(a->gbg[r],  a->gbg[r-1],  a->cols);
    }
    grid_blank_row(a, top);
}
static void grid_index(struct app *a) {
    if (a->cy == sr_bottom(a)) { int x = a->cx; grid_scroll(a); a->cx = x; }
    else if (a->cy < a->rows - 1) a->cy++;
}
static void grid_nl(struct app *a) { a->cx = 0; a->wrap_pend = 0; grid_index(a); }
static void grid_erase(struct app *a, int n, int cx0, int cy0) {
    int avail = (a->cy - cy0) * a->cols + (a->cx - cx0);
    if (n > avail) n = avail;
    for (int i = 0; i < n; i++) {
        if (a->cx > 0) a->cx--;
        else if (a->cy > 0) { a->cy--; a->cx = a->cols - 1; }
        a->grid[a->cy][a->cx] = ' ';
        a->gcol[a->cy][a->cx] = 0; a->gbg[a->cy][a->cx] = 0;
    }
    a->wrap_pend = 0;
}
static void cur_attrs(struct app *a, uint8_t *fg, uint8_t *bg) {
    uint8_t f = a->curcol, b = a->curbg;
    if (a->sgr_inv) {
        uint8_t nf = b ? (uint8_t)(b - 1) : 1;
        uint8_t nb = (uint8_t)(f + 1);
        f = nf; b = nb;
    }
    *fg = f; *bg = b;
}
static void grid_putc(struct app *a, char ch) {
    a->gdirty = 1;
    if (ch == '\n') { grid_nl(a); return; }
    if (ch == '\r') { a->cx = 0; a->wrap_pend = 0; return; }
    if (ch == '\t') {
        int stop = (a->cx + 8) & ~7;
        if (stop > a->cols - 1) stop = a->cols - 1;
        while (a->cx < stop) { a->grid[a->cy][a->cx] = ' '; a->cx++; }
        a->wrap_pend = 0;
        return;
    }
    if (ch == 8) { if (a->cx > 0) a->cx--; a->wrap_pend = 0; return; }
    if ((unsigned char)ch < 0x20 || (unsigned char)ch == 0x7F) return;
    if (a->wrap_pend) {
        if (a->no_wrap) a->cx = a->cols - 1;
        else { a->cx = 0; grid_index(a); }
        a->wrap_pend = 0;
    }
    if (a->cx >= a->cols) a->cx = a->cols - 1;
    uint8_t fg, bg; cur_attrs(a, &fg, &bg);
    a->grid[a->cy][a->cx] = ch;
    a->gcol[a->cy][a->cx] = fg;
    a->gbg[a->cy][a->cx]  = bg;
    if (a->cx + 1 >= a->cols) a->wrap_pend = 1;
    else a->cx++;
}

static void cursor_back(struct app *a, int k) {
    while (k-- > 0) {
        if (a->cx > 0) a->cx--;
        else if (a->cy > 0) { a->cy--; a->cx = a->cols - 1; }
    }
    a->gdirty = 1;
}
static void cursor_fwd(struct app *a, int k) {
    while (k-- > 0)
        if (++a->cx >= a->cols) { a->cx = 0; grid_index(a); }
    a->wrap_pend = 0;
    a->gdirty = 1;
}
static void emit_range(struct app *a, const char *buf, unsigned i, unsigned j) {
    for (; i < j; i++) grid_putc(a, buf[i]);
}

static char g_clip[CLIP_MAX];
static int  g_clip_len;
void clip_set(const char *s, int n) {
    if (n < 0) n = 0;
    if (n > CLIP_MAX - 1) n = CLIP_MAX - 1;
    for (int i = 0; i < n; i++) g_clip[i] = s[i];
    g_clip[n] = 0; g_clip_len = n;
}
int clip_get(char *out, int max) {
    int n = g_clip_len;
    if (n > max - 1) n = max - 1;
    for (int i = 0; i < n; i++) out[i] = g_clip[i];
    if (max > 0) out[n] = 0;
    return n;
}

static char app_cell(struct app *a, int r, int c) {
    if (r < 0 || r >= a->rows || c < 0 || c >= a->cols) return ' ';
    int L = (a->sb_count - a->view) + r;
    if (L >= 0 && L < a->sb_count) return a->sb[L][c];
    if (L >= a->sb_count && (L - a->sb_count) < a->rows) return a->grid[L - a->sb_count][c];
    return ' ';
}

static void sel_ordered(struct app *a, int *r0, int *c0, int *r1, int *c1) {
    *r0 = a->sel_r0; *c0 = a->sel_c0; *r1 = a->sel_r1; *c1 = a->sel_c1;
    if (*r1 < *r0 || (*r1 == *r0 && *c1 < *c0)) {
        int tr = *r0, tc = *c0; *r0 = *r1; *c0 = *c1; *r1 = tr; *c1 = tc;
    }
}

static uint32_t term_bg_blend(uint32_t wp) {
    int wr = (int)((wp >> 16) & 0xFF), wg = (int)((wp >> 8) & 0xFF), wb = (int)(wp & 0xFF);
    int r = 10 + (wr - 10) * 18 / 100, g = 10 + (wg - 10) * 18 / 100, b = 10 + (wb - 10) * 18 / 100;
    return (uint32_t)(r << 16 | g << 8 | b);
}
void app_render(app_t *a, int px, int py, int focused) {
    for (int r = 0; r < a->rows; r++) {
        int L = (a->sb_count - a->view) + r;
        for (int c = 0; c < a->cols; c++) {
            char ch = ' '; uint32_t fg = 0x33FF66; uint8_t bgi = 0;
            if (L >= 0 && L < a->sb_count) {
                ch = a->sb[L][c];
                uint8_t sc = a->sbcol[L][c];
                fg = sc ? app_palette[sc & 15] : 0x33FF66;
            } else if (L >= a->sb_count && (L - a->sb_count) < a->rows) {
                int gr = L - a->sb_count; ch = a->grid[gr][c];
                fg = app_palette[a->gcol[gr][c] & 15];
                bgi = a->gbg[gr][c];
            }
            int cx = px + c * font_width, cy = py + r * font_height;
            uint32_t bg = bgi ? app_palette[(bgi - 1) & 15]
                              : term_bg_blend(desktop_wallpaper_sample(cx, cy));
            fb_glyph(cx, cy, ch, fg, bg);
        }
    }
    if (a->sb_count > 0) {
        int total = a->sb_count + a->rows;
        int sbx = px + a->cols * font_width + 1;
        int trackh = a->rows * font_height;
        fb_fill_rect(sbx, py, 3, trackh, 0x202428);
        int th = trackh * a->rows / total; if (th < 8) th = 8;
        int top = a->sb_count - a->view;
        int ty = py + (trackh - th) * top / (a->sb_count ? a->sb_count : 1);
        fb_fill_rect(sbx, ty, 3, th, 0x6A7480);
    } else if (a->view > 0)
        fb_glyph(px + (a->cols - 1) * font_width, py, '^', 0xFFD060, 0x0A0A0A);
    if (a->sel_on) {
        int r0, c0, r1, c1; sel_ordered(a, &r0, &c0, &r1, &c1);
        for (int r = r0; r <= r1 && r < a->rows; r++) {
            if (r < 0) continue;
            int cs = (r == r0) ? c0 : 0, ce = (r == r1) ? c1 : a->cols;
            for (int c = cs; c < ce && c < a->cols; c++)
                fb_glyph(px + c * font_width, py + r * font_height, app_cell(a, r, c), 0xFFFFFF, 0x2C66D6);
        }
    }
    if (focused && !a->gfx && !a->caret_off) {
        int cr = a->cy + a->view;
        if (cr >= 0 && cr < a->rows && a->cx >= 0 && a->cx < a->cols) {
            char ch = a->grid[a->cy][a->cx];
            int cx = px + a->cx * font_width, cy = py + cr * font_height;
            if ((timer_ticks() / timer_hz()) & 1)
                fb_glyph(cx, cy, (ch && ch != ' ') ? ch : ' ', 0x0A0A0A, 0x33FF66);
            else
                fb_glyph(cx, cy, ch ? ch : ' ', 0x33FF66, term_bg_blend(desktop_wallpaper_sample(cx, cy)));
        }
    }
}

int app_alive(app_t *a) { return a && a->used && !a->exited; }

int app_slot_max(void) { return MAX_APPS; }
app_t *app_exited_slot(int i) {
    if (i < 0 || i >= MAX_APPS) return 0;
    struct app *a = &apps[i];
    if (!a->used || !a->exited || a->zombie) return 0;
    return (app_t *)a;
}

int app_shows_caret(app_t *a) { return a && !a->gfx && !a->caret_off; }

static struct app *app_by_pid(int pid) {
    for (int i = 0; i < MAX_APPS; i++) if (apps[i].used && apps[i].pid == pid) return &apps[i];
    return 0;
}

long app_process_vm_read(int pid, uint64_t raddr, void *local, uint64_t len) {
    struct app *me = cur(), *t = app_by_pid(pid);
    if (!me || !t || !t->used) return -1;
    if (t != me && t->parent != me->pid && me->parent != t->pid) return -1;
    uint8_t *out = (uint8_t *)local;
    uint64_t done = 0;
    while (done < len) {
        uint64_t va = raddr + done;
        uint64_t phys = vmm_translate_in(t->cr3, va);
        if (!phys) break;
        uint64_t chunk = 0x1000 - (va & 0xFFF);
        if (chunk > len - done) chunk = len - done;
        const uint8_t *src = (const uint8_t *)hhdm(phys);
        for (uint64_t i = 0; i < chunk; i++) out[done + i] = src[i];
        done += chunk;
    }
    return (long)done;
}

long app_process_vm_write(int pid, uint64_t raddr, const void *local, uint64_t len) {
    struct app *me = cur(), *t = app_by_pid(pid);
    if (!me || !t || !t->used) return -1;
    if (t != me && t->parent != me->pid && me->parent != t->pid) return -1;
    const uint8_t *in = (const uint8_t *)local;
    uint64_t done = 0;
    while (done < len) {
        uint64_t va = raddr + done;
        uint64_t vpage = va & ~(uint64_t)0xFFF;
        uint64_t pte = vmm_pte_in(t->cr3, vpage);
        if (!(pte & PTE_PRESENT)) break;
        uint64_t frame = pte & PTE_ADDR_MASK;
        if ((pte & PTE_COW) || pmm_refcount(frame) != 0) {
            uint64_t nf = pmm_alloc_frame();
            if (!nf) break;
            uint8_t *s = (uint8_t *)hhdm(frame), *d = (uint8_t *)hhdm(nf);
            memcpy(d, s, PAGE_SIZE);
            vmm_set_pte_in(t->cr3, vpage, nf | PTE_PRESENT | PTE_USER | PTE_WRITABLE | (pte & PTE_NX));
            pmm_free_frame(frame);
            frame = nf;
        } else if (!(pte & PTE_WRITABLE)) {
            break;
        }
        uint64_t off = va & 0xFFF;
        uint64_t chunk = 0x1000 - off; if (chunk > len - done) chunk = len - done;
        uint8_t *dst = (uint8_t *)hhdm(frame + off);
        for (uint64_t i = 0; i < chunk; i++) dst[i] = in[done + i];
        done += chunk;
    }
    return (long)done;
}

int app_setrlimit(int resource, uint64_t val) {
    struct app *a = cur(); if (!a) return -1;
    uint64_t v = (val == RLIM_INFINITY) ? 0 : val;
    if (resource == RLIMIT_NPROC)  { a->rlim_nproc  = v; return 0; }
    if (resource == RLIMIT_AS)     { a->rlim_as     = v; return 0; }
    if (resource == RLIMIT_DATA)   { a->rlim_data   = v; return 0; }
    if (resource == RLIMIT_NOFILE) { a->rlim_nofile = v; return 0; }
    if (resource == RLIMIT_CPU)    { a->rlim_cpu    = v; return 0; }
    if (resource == RLIMIT_FSIZE)  { a->rlim_fsize  = v; return 0; }
    if (resource == RLIMIT_MEMLOCK) { a->rlim_memlock = v; return 0; }
    if (resource == RLIMIT_CORE)   { a->rlim_core    = v; return 0; }
    return -1;
}
uint64_t app_getrlimit(int resource) {
    struct app *a = cur(); if (!a) return RLIM_INFINITY;
    uint64_t v = (resource == RLIMIT_NPROC)  ? a->rlim_nproc  :
                 (resource == RLIMIT_AS)     ? a->rlim_as     :
                 (resource == RLIMIT_DATA)   ? a->rlim_data   :
                 (resource == RLIMIT_NOFILE) ? a->rlim_nofile :
                 (resource == RLIMIT_CPU)    ? a->rlim_cpu    :
                 (resource == RLIMIT_FSIZE)  ? a->rlim_fsize  :
                 (resource == RLIMIT_MEMLOCK) ? a->rlim_memlock :
                 (resource == RLIMIT_CORE)   ? a->rlim_core   : 0;
    return v ? v : RLIM_INFINITY;
}
long app_prlimit(int pid, int resource, uint64_t newval, int do_set) {
    struct app *t = pid ? app_by_pid(pid) : cur();
    if (!t) return (long)RLIM_INFINITY;
    uint64_t *slot = (resource == RLIMIT_NPROC)  ? &t->rlim_nproc :
                     (resource == RLIMIT_AS)     ? &t->rlim_as :
                     (resource == RLIMIT_DATA)   ? &t->rlim_data :
                     (resource == RLIMIT_NOFILE) ? &t->rlim_nofile :
                     (resource == RLIMIT_CPU)    ? &t->rlim_cpu :
                     (resource == RLIMIT_FSIZE)  ? &t->rlim_fsize :
                     (resource == RLIMIT_MEMLOCK) ? &t->rlim_memlock :
                     (resource == RLIMIT_CORE)   ? &t->rlim_core : 0;
    if (!slot) return (long)RLIM_INFINITY;
    uint64_t old = *slot ? *slot : RLIM_INFINITY;
    if (do_set) *slot = (newval == RLIM_INFINITY) ? 0 : newval;
    return (long)old;
}
static int lim_dec(char *b, int p, int max, uint64_t v) {
    char t[24]; int n = 0;
    if (v == 0) t[n++] = '0';
    while (v) { t[n++] = (char)('0' + v % 10); v /= 10; }
    while (n > 0 && p < max - 1) b[p++] = t[--n];
    return p;
}
int app_format_limits(app_t *ap, char *b, int max) {
    struct app *a = (struct app *)ap;
    if (!a || max <= 0) return 0;
    int p = 0;
    p = maps_str(b, p, max, "Limit           Value\n");
    struct { const char *name; uint64_t v; } row[8] = {
        { "RLIMIT_AS       ", a->rlim_as },
        { "RLIMIT_DATA     ", a->rlim_data },
        { "RLIMIT_NPROC    ", a->rlim_nproc },
        { "RLIMIT_NOFILE   ", a->rlim_nofile },
        { "RLIMIT_CPU      ", a->rlim_cpu },
        { "RLIMIT_FSIZE    ", a->rlim_fsize },
        { "RLIMIT_MEMLOCK  ", a->rlim_memlock },
        { "RLIMIT_CORE     ", a->rlim_core },
    };
    for (int i = 0; i < 8; i++) {
        p = maps_str(b, p, max, row[i].name);
        if (row[i].v == 0) p = maps_str(b, p, max, "unlimited");
        else                p = lim_dec(b, p, max, row[i].v);
        p = maps_str(b, p, max, "\n");
    }
    return p;
}
static int auxv_put(char *b, int p, int max, uint64_t type, uint64_t val) {
    for (int k = 0; k < 8 && p < max; k++) b[p++] = (char)(type >> (8 * k));
    for (int k = 0; k < 8 && p < max; k++) b[p++] = (char)(val  >> (8 * k));
    return p;
}
int app_format_auxv(app_t *ap, char *b, int max) {
    struct app *a = (struct app *)ap;
    if (!a || max <= 0) return 0;
    int p = 0;
    p = auxv_put(b, p, max, AT_PAGESZ, PAGE_SIZE);
    p = auxv_put(b, p, max, AT_ENTRY,  a->entry);
    p = auxv_put(b, p, max, AT_CLKTCK, 100);
    p = auxv_put(b, p, max, AT_UID,    0);
    p = auxv_put(b, p, max, AT_EUID,   0);
    p = auxv_put(b, p, max, AT_GID,    0);
    p = auxv_put(b, p, max, AT_EGID,   0);
    p = auxv_put(b, p, max, AT_SECURE, 0);
    p = auxv_put(b, p, max, AT_NULL,   0);
    return p;
}
static uint64_t app_vma_total(struct app *a) {
    uint64_t t = 0;
    for (int i = 0; i < a->nvma; i++) t += a->vma[i].len;
    return t;
}
static int app_pid_alive(int pid) {
    struct app *a = app_by_pid(pid);
    return a && !a->exited;
}
static void app_wake_waiter(int pid) {
    struct app *a = app_by_pid(pid);
    if (!a || !a->waiting) return;
    if (a->task) task_wake((task_t *)a->task);
    for (int k = 0; k < APP_MAXTHREAD; k++)
        if (a->thr[k] && a->thr[k]->state != TASK_DEAD) task_wake(a->thr[k]);
}
static void app_free_zombie_children(int ppid) {
    for (int i = 0; i < MAX_APPS; i++)
        if (apps[i].used && apps[i].zombie && apps[i].parent == ppid) apps[i].used = 0;
}
static void app_notify_pdeathsig(int ppid) {
    for (int i = 0; i < MAX_APPS; i++)
        if (apps[i].used && !apps[i].exited && apps[i].parent == ppid && apps[i].pdeathsig)
            app_request_signal(&apps[i], apps[i].pdeathsig);
}

static int app_reap_children_of(struct app *me) {
    int did = 0;
    for (int i = 0; i < MAX_APPS; i++) {
        struct app *c = &apps[i];
        if (!c->used || !c->exited || c->zombie || c->parent != me->pid) continue;
        if (app_reap((app_t *)c)) did = 1;
    }
    return did;
}

void app_note_kill_sig(int sig) { struct app *a = cur(); if (a) a->kill_sig = sig; }

long app_wait4_sig(int pid, int *status, int *killsig, int nohang);
long app_wait4(int pid, int *status, int nohang) { return app_wait4_sig(pid, status, 0, nohang); }
long app_wait4_sig(int pid, int *status, int *killsig, int nohang) {
    struct app *me = cur();
    if (!me) return -1;
    for (;;) {
        app_reap_children_of(me);
        uint64_t f = irq_save();
        struct app *z = 0; int have = 0, finishing = 0;
        for (int i = 0; i < MAX_APPS; i++) {
            struct app *c = &apps[i];
            if (!c->used || c->parent != me->pid) continue;
            if (pid > 0 && c->pid != pid) continue;
            have = 1;
            if (c->zombie) { z = c; break; }
            if (c->exited) finishing = 1;
        }
        if (z) {
            int code = z->exit_code, cpid = z->pid, ks = z->kill_sig;
            z->used = 0; z->zombie = 0;
            irq_restore(f);
            if (status) *status = code;
            if (killsig) *killsig = ks;
            return cpid;
        }
        if (!have) { irq_restore(f); return -1; }
        if (nohang) { irq_restore(f); return 0; }
        if (finishing) { irq_restore(f); task_sleep_ms(1); continue; }
        me->waiting = 1;
        irq_restore(f);
        task_block();
        me->waiting = 0;
    }
}
long app_waitpid(int pid, int *status) { return app_wait4(pid, status, 0); }
long app_waitid(int idtype, int id, struct siginfo *si, int options) {
    struct app *me = cur(); if (!me) return -1;
    int want = id;
    if (idtype == P_PIDFD) {
        if (id < 0 || id >= APP_NFD || !me->fd[id].used || me->fd[id].type != 7) return -1;
        want = me->fd[id].obj; idtype = P_PID;
    }
    for (;;) {
        app_reap_children_of(me);
        uint64_t f = irq_save();
        struct app *z = 0; int have = 0;
        for (int i = 0; i < MAX_APPS; i++) {
            struct app *c = &apps[i];
            if (!c->used || c->parent != me->pid) continue;
            if (idtype == P_PID && c->pid != want) continue;
            have = 1;
            if (c->zombie) { z = c; break; }
        }
        if (z) {
            int code = z->exit_code, cpid = z->pid, ks = z->kill_sig;
            if (!(options & WNOWAIT)) { z->used = 0; z->zombie = 0; }
            irq_restore(f);
            if (si) { si->si_signo = SIGCHLD; si->si_errno = 0; si->si_code = ks ? CLD_KILLED : CLD_EXITED;
                      si->si_pid = cpid; si->si_uid = 0; si->si_status = ks ? ks : code; }
            return 0;
        }
        if (!have) { irq_restore(f); return -1; }
        if (options & WNOHANG) { irq_restore(f); if (si) { si->si_pid = 0; si->si_signo = SIGCHLD; } return 0; }
        me->waiting = 1;
        irq_restore(f);
        task_block(); me->waiting = 0;
    }
}

void app_task_forget_everywhere(void *t);
static void app_fd_release(struct app *a);
static int app_task_reapable(task_t *t) {
    if (!t) return 1;
    if (t->state == TASK_DEAD)
        return __atomic_load_n(&t->off_cpu, __ATOMIC_ACQUIRE) != 0;
    if (t->state == TASK_STOPPED) return task_off_stack(t);
    return 0;
}
static void app_task_release(task_t *t) {
    if (!t) return;
    if (t->state == TASK_DEAD && __atomic_load_n(&t->off_cpu, __ATOMIC_ACQUIRE))
        task_free(t);
    else
        task_stop(t);
}
int app_reap(app_t *a) {
    if (!a) return 1;
    if (a->zombie) return 1;
    if (a->used && a->exited && (!a->task || app_task_reapable(a->task))) {
        {   int on_core = 0;
            for (int i = 0; i < APP_MAXTHREAD; i++) {
                task_t *t = a->thr[i];
                if (!t || app_task_reapable(t)) continue;
                task_stop(t);
                if (task_is_on_cpu(t)) on_core = 1;
            }
            if (on_core) return 0;
        }
        if (__atomic_exchange_n(&a->reaping, 1, __ATOMIC_ACQ_REL)) return 0;
        {
            uint64_t uf = irq_save();
            if (g_uffd.active && g_uffd.owner == a) {
                g_uffd.active = 0; g_uffd.pending = 0;
                if (g_uffd.monitor_waiting && g_uffd.monitor) task_wake(g_uffd.monitor);
            }
            irq_restore(uf);
        }
        vfs_cwd_forget(a);
        flock_release_pid(a->pid);
        pty_release_pid(a->pid);
        app_fd_release(a);
        if (a->task) {
            task_t *mt = a->task;
            app_task_forget_everywhere(mt);
            if (app_task_reapable(mt))
                app_task_release(mt);
            else
                task_stop(mt);
        }
        a->task = 0;
        for (int i = 0; i < APP_MAXTHREAD; i++) {
            task_t *t = a->thr[i];
            if (!t) continue;
            app_task_forget_everywhere(t);
            if (app_task_reapable(t)) app_task_release(t);
            else task_stop(t);
            a->thr[i] = 0;
        }
        {
            uint64_t flags2;
            __asm__ volatile("pushfq; pop %0; cli" : "=r"(flags2) :: "memory");
            uint64_t old_cr3_reap = task_cr3_borrow(a->cr3);
            app_msync_of(a, 0, (uint64_t)-1);
            task_cr3_return(old_cr3_reap);
            __asm__ volatile("push %0; popfq" : : "r"(flags2) : "memory", "cc");
        }
        for (int vi = 0; vi < a->nvma; vi++)
            if (a->vma[vi].mfd >= 0) { memfd_unref(a->vma[vi].mfd); a->vma[vi].mfd = -1; }
        app_cow_quarantine_flush(a);
        if (!a->cr3_borrowed) vmm_destroy_address_space(a->cr3);
        a->cr3_borrowed = 0;
        a->cr3 = 0;
        if (a->gfx) { kfree(a->gfx); a->gfx = 0; }
        if (a->alt) { kfree(a->alt); a->alt = 0; a->alt_on = 0; }
        app_notify_pdeathsig(a->pid);
        if (a->parent && app_pid_alive(a->parent)) {
            uint64_t wf = irq_save();
            a->zombie = 1;
            app_wake_waiter(a->parent);
            irq_restore(wf);
            app_request_signal(app_by_pid(a->parent), SIGCHLD);
            return 1;
        }
        app_free_zombie_children(a->pid);
        a->used = 0;
    }
    return !a->used;
}

int app_reap_selftest(void) {
    int fails = 0;
    struct app *a = app_slot_claim();
    if (!a) { kprintf("[reaptest] no free app slot (skipped)\n"); return 0; }
    int slot = (int)(a - apps);
    memset(a, 0, sizeof *a);
    a->used = 1; a->exited = 1; a->task = 0; a->parent = 0;
    app_slot_publish(a);
    a->pid = 0x7000 + slot;
    a->nvma = 0;
    __asm__ volatile("mov %%cr3, %0" : "=r"(a->cr3));
    a->cr3_borrowed = 1;

    a->reaping = 1;
    int rc = app_reap((app_t *)a);
    if (rc != 0)   { kprintf("[reaptest] FAIL a second reaper reported success (%d)\n", rc); fails++; }
    else             kprintf("[reaptest] ok   a second reaper is turned away\n");
    if (!a->used)  { kprintf("[reaptest] FAIL a second reaper FREED the slot -- this is the double free\n"); fails++; }
    else             kprintf("[reaptest] ok   ...and changed nothing: the slot is still allocated\n");

    a->reaping = 0;
    rc = app_reap((app_t *)a);
    if (!rc)       { kprintf("[reaptest] FAIL an unclaimed reap did not complete\n"); fails++; }
    else             kprintf("[reaptest] ok   an unclaimed reap completes normally\n");
    if (a->used)   { kprintf("[reaptest] FAIL the slot was not released\n"); fails++; }
    else             kprintf("[reaptest] ok   ...and releases the slot\n");

    a->used = 0;
    if (fails) kprintf("[reaptest] REAPSELFTEST FAILED (%d)\n", fails);
    else       kprintf("[reaptest] REAPSELFTEST PASSED (4 checks)\n");
    return fails;
}

void app_request_kill(app_t *a) {
    if (a && a->used && !a->exited) {
        uint64_t f = irq_save();
        a->kill = 1;
        task_wake(a->task);
        irq_restore(f);
    }
}

void app_kill_check(void) {
    struct app *a = cur();
    if (a && a->kill) { a->exited = 1; app_stop_siblings(a); task_exit(); }
}

int app_dirty_clear(app_t *a) { int d = a->gdirty; a->gdirty = 0; return d; }

#define SIGINT 2
#define TIO_ICRNL  0x0100u
#define TIO_ISIG   0x0001u
#define TIO_ICANON 0x0002u
#define TIO_ECHO   0x0008u
static void tio_defaults(struct app *a) {
    if (!a || a->tio_valid) return;
    a->tio_iflag = 0x0500;
    a->tio_oflag = 0x0005;
    a->tio_cflag = 0x00BF;
    a->tio_lflag = 0x8A3B;
    for (int i = 0; i < 19; i++) a->tio_cc[i] = 0;
    a->tio_cc[0] = 3; a->tio_cc[1] = 28; a->tio_cc[2] = 127; a->tio_cc[3] = 21;
    a->tio_cc[4] = 4; a->tio_cc[6] = 1;  a->tio_cc[8] = 17;  a->tio_cc[9] = 19;
    a->tio_cc[10] = 26;
    a->tio_valid = 1;
}
int app_termios_get(uint32_t *ifl, uint32_t *ofl, uint32_t *cfl, uint32_t *lfl, uint8_t *cc) {
    struct app *a = cur(); if (!a) return -1;
    tio_defaults(a);
    if (ifl) *ifl = a->tio_iflag; if (ofl) *ofl = a->tio_oflag;
    if (cfl) *cfl = a->tio_cflag; if (lfl) *lfl = a->tio_lflag;
    if (cc) for (int i = 0; i < 19; i++) cc[i] = a->tio_cc[i];
    return 0;
}
int app_termios_set(uint32_t ifl, uint32_t ofl, uint32_t cfl, uint32_t lfl, const uint8_t *cc) {
    struct app *a = cur(); if (!a) return -1;
    tio_defaults(a);
    if (((a->tio_iflag ^ ifl) & TIO_ICRNL) || ((a->tio_lflag ^ lfl) & (TIO_ICANON | TIO_ECHO | TIO_ISIG)))
        kprintf("[tty] pid %d set termios: %s, echo %s, signals %s, Return -> %s\n",
                a->pid, (lfl & TIO_ICANON) ? "canonical" : "RAW",
                (lfl & TIO_ECHO) ? "on" : "off", (lfl & TIO_ISIG) ? "on" : "off",
                (ifl & TIO_ICRNL) ? "NL" : "CR");
    a->tio_iflag = ifl; a->tio_oflag = ofl; a->tio_cflag = cfl; a->tio_lflag = lfl;
    if (cc) for (int i = 0; i < 19; i++) a->tio_cc[i] = cc[i];
    return 0;
}
static int tio_wants_cr(struct app *a) {
    if (!a) return 0;
    tio_defaults(a);
    return (a->tio_iflag & TIO_ICRNL) ? 0 : 1;
}
static int tio_wants_isig(struct app *a) {
    if (!a) return 1;
    tio_defaults(a);
    return (a->tio_lflag & TIO_ISIG) ? 1 : 0;
}
int app_tio_echo(void) {
    struct app *a = cur(); if (!a) return 1;
    tio_defaults(a);
    return (a->tio_lflag & TIO_ECHO) ? 1 : 0;
}

void app_key(app_t *a, char c) {
    if ((unsigned char)c == 0x83 && !tio_wants_isig(a)) {
        c = 0x03;
    } else {
        if ((unsigned char)c == 0x83 && fg_pgid) { app_killpg(fg_pgid, SIGINT); return; }
        if ((unsigned char)c == 0x83 && a->sig_handler[SIGINT]) { app_request_signal(a, SIGINT); return; }
    }
    if (c == 0x15 && !a->caret_off) {
        if (a->view < a->sb_count) { a->view += 4; if (a->view > a->sb_count) a->view = a->sb_count; a->gdirty = 1; }
        return;
    }
    if (c == 0x16 && !a->caret_off) {
        if (a->view > 0) { a->view -= 4; if (a->view < 0) a->view = 0; a->gdirty = 1; }
        return;
    }
    if (a->view != 0) { a->view = 0; a->gdirty = 1; }
    uint64_t f = irq_save();
    int n = (a->ih + 1) % IQ_SIZE;
    if (n != a->it) { a->iq[a->ih] = c; a->ih = n; }
    task_wake(a->task);
    irq_restore(f);
}
static int iq_has(struct app *a) {
    return a && (a->paste_pos < a->paste_len || a->ih != a->it);
}
static int iq_count(struct app *a) {
    if (!a) return 0;
    int paste = (a->paste_pos < a->paste_len) ? (a->paste_len - a->paste_pos) : 0;
    int ring  = (a->ih - a->it + IQ_SIZE) % IQ_SIZE;
    return paste + ring;
}
static int iq_get(struct app *a) {
    if (a->paste_pos < a->paste_len)
        return (unsigned char)a->pastebuf[a->paste_pos++];
    if (a->ih == a->it) return -1;
    char c = a->iq[a->it]; a->it = (a->it + 1) % IQ_SIZE; return (unsigned char)c;
}

int app_sys_pollkey(void) { app_kill_check(); return iq_get(cur()); }

static uint8_t ansi_color(int code, int bold);
static uint8_t ansi_rgb(int r, int g, int b);
static uint8_t ansi_256(int idx) {
    if (idx < 0) idx = 0;
    if (idx < 8)   return ansi_color(30 + idx, 0);
    if (idx < 16)  return ansi_color(90 + (idx - 8), 0);
    if (idx < 232) { int c = idx - 16;
                     int r = (c / 36) * 51, g = ((c / 6) % 6) * 51, b = (c % 6) * 51;
                     return ansi_rgb(r, g, b); }
    { int v = 8 + (idx - 232) * 10; return ansi_rgb(v, v, v); }
}
static uint8_t ansi_rgb(int r, int g, int b) {
    int mx = r > g ? (r > b ? r : b) : (g > b ? g : b);
    int mn = r < g ? (r < b ? r : b) : (g < b ? g : b);
    int bright = mx > 160;
    if (mx - mn < 40) return mx < 64 ? 8 : (mx < 170 ? 0 : 1);
    if (r == mx && g > b + 40) return bright ? 12 : 3;
    if (r == mx) return (b > g + 40) ? (bright ? 11 : 5) : (bright ? 13 : 2);
    if (g == mx) return (b > r + 40) ? (bright ? 10 : 4) : (bright ? 9 : 0);
    return bright ? 14 : 6;
}

static const uint8_t ansi_base8[8]   = { 8, 2, 0, 3, 6, 5, 4, 1 };
static const uint8_t ansi_bright8[8] = { 8, 13, 9, 12, 14, 11, 10, 1 };
static uint8_t ansi_color(int code, int bold) {
    if (code >= 90 && code <= 97) return ansi_bright8[code - 90];
    if (code >= 30 && code <= 37) return (bold ? ansi_bright8 : ansi_base8)[code - 30];
    return 0;
}
static uint8_t ansi_bold(uint8_t col) {
    for (int i = 0; i < 8; i++) if (ansi_base8[i] == col) return ansi_bright8[i];
    return col;
}

static void iq_push_raw(struct app *a, char c) {
    if (!a) return;
    uint64_t f = irq_save();
    int n = (a->ih + 1) % IQ_SIZE;
    if (n != a->it) { a->iq[a->ih] = c; a->ih = n; }
    irq_restore(f);
}
static void term_reply(struct app *a, const char *s) {
    for (int i = 0; s[i]; i++) iq_push_raw(a, s[i]);
    if (a->task) task_wake(a->task);
}
static void term_num(char *out, int v) {
    char t[8]; int n = 0;
    if (v <= 0) { out[0] = '0'; out[1] = 0; return; }
    while (v && n < 7) { t[n++] = (char)('0' + v % 10); v /= 10; }
    int k = 0; while (n) out[k++] = t[--n];
    out[k] = 0;
}
static void term_erase_cells(struct app *a, int r, int x0, int x1) {
    if (r < 0 || r >= a->rows) return;
    if (x0 < 0) x0 = 0;
    if (x1 > a->cols) x1 = a->cols;
    uint8_t fg, bg; cur_attrs(a, &fg, &bg); (void)fg;
    for (int x = x0; x < x1; x++) { a->grid[r][x] = ' '; a->gcol[r][x] = 0; a->gbg[r][x] = bg; }
}
static void alt_enter(struct app *a) {
    if (a->alt_on) return;
    if (!a->alt) { a->alt = kmalloc(sizeof *a->alt); if (!a->alt) return; }
    struct altscreen *s = a->alt;
    memcpy(s->grid, a->grid, sizeof s->grid);
    memcpy(s->gcol, a->gcol, sizeof s->gcol);
    memcpy(s->gbg,  a->gbg,  sizeof s->gbg);
    s->cx = a->cx; s->cy = a->cy;
    s->curcol = a->curcol; s->curbg = a->curbg; s->bold = a->sgr_bold; s->inv = a->sgr_inv;
    s->sr_top = a->sr_top; s->sr_bot = a->sr_bot;
    s->sb_count = a->sb_count; s->view = a->view;
    a->alt_on = 1;
    for (int r = 0; r < a->rows; r++) grid_blank_row(a, r);
    a->cx = a->cy = 0; a->wrap_pend = 0;
    a->sr_top = 0; a->sr_bot = 0;
    a->view = 0;
    a->gdirty = 1;
}
static void alt_leave(struct app *a) {
    if (!a->alt_on || !a->alt) { a->alt_on = 0; return; }
    struct altscreen *s = a->alt;
    memcpy(a->grid, s->grid, sizeof s->grid);
    memcpy(a->gcol, s->gcol, sizeof s->gcol);
    memcpy(a->gbg,  s->gbg,  sizeof s->gbg);
    a->cx = s->cx; a->cy = s->cy; a->wrap_pend = 0;
    a->curcol = s->curcol; a->curbg = s->curbg; a->sgr_bold = s->bold; a->sgr_inv = s->inv;
    a->sr_top = s->sr_top; a->sr_bot = s->sr_bot;
    a->sb_count = s->sb_count; a->view = s->view;
    a->alt_on = 0;
    a->gdirty = 1;
}
static void term_priv_mode(struct app *a, int n, int set) {
    switch (n) {
    case 7:    a->no_wrap = set ? 0 : 1; break;
    case 25:   a->caret_off = set ? 0 : 1; break;
    case 1047:
    case 1049: if (set) alt_enter(a); else alt_leave(a); break;
    case 2004: a->bracket_paste = set ? 1 : 0; break;
    default:   break;
    }
}
static void ansi_csi(struct app *a, char final) {
    int p[16] = {0}, np = 0, cur = 0;
    for (int i = 0; i < a->csilen; i++) {
        char c = a->csi[i];
        if (c >= '0' && c <= '9') cur = cur * 10 + (c - '0');
        else if (c == ';') { if (np < 15) p[np++] = cur; cur = 0; }
    }
    if (np < 16) p[np++] = cur;
    int n = p[0] ? p[0] : 1;
    int top = sr_topr(a), bot = sr_bottom(a);

    if (a->csipriv == '?') {
        if (final == 'h' || final == 'l')
            for (int i = 0; i < np; i++) term_priv_mode(a, p[i], final == 'h');
        a->gdirty = 1;
        return;
    }
    if (a->csipriv) { a->gdirty = 1; return; }

    switch (final) {
    case 'm': {
        for (int i = 0; i < np; i++) {
            int v = p[i];
            if (v == 0) { a->curcol = 0; a->curbg = 0; a->sgr_bold = 0; a->sgr_inv = 0; }
            else if (v == 1) { a->sgr_bold = 1; a->curcol = ansi_bold(a->curcol); }
            else if (v == 22) a->sgr_bold = 0;
            else if (v == 7)  a->sgr_inv = 1;
            else if (v == 27) a->sgr_inv = 0;
            else if (v == 39) a->curcol = 0;
            else if (v == 49) a->curbg = 0;
            else if ((v >= 30 && v <= 37) || (v >= 90 && v <= 97)) a->curcol = ansi_color(v, a->sgr_bold);
            else if (v >= 40 && v <= 47) a->curbg = (uint8_t)(1 + ansi_color(v - 10, 0));
            else if (v >= 100 && v <= 107) a->curbg = (uint8_t)(1 + ansi_color(v - 60, 0));
            else if (v == 38 && i + 2 < np && p[i + 1] == 5) { a->curcol = ansi_256(p[i + 2]); i += 2; }
            else if (v == 48 && i + 2 < np && p[i + 1] == 5) { a->curbg = (uint8_t)(1 + ansi_256(p[i + 2])); i += 2; }
            else if (v == 38 && i + 4 < np && p[i + 1] == 2) { a->curcol = ansi_rgb(p[i+2], p[i+3], p[i+4]); i += 4; }
            else if (v == 48 && i + 4 < np && p[i + 1] == 2) { a->curbg = (uint8_t)(1 + ansi_rgb(p[i+2], p[i+3], p[i+4])); i += 4; }
        }
        break;
    }
    case 'G':
        a->cx = (p[0] ? p[0] : 1) - 1;
        if (a->cx < 0) a->cx = 0; if (a->cx >= a->cols) a->cx = a->cols - 1;
        a->wrap_pend = 0;
        break;
    case 'd':
        a->cy = (p[0] ? p[0] : 1) - 1;
        if (a->cy < 0) a->cy = 0; if (a->cy >= a->rows) a->cy = a->rows - 1;
        break;
    case 'A': a->cy -= n; if (a->cy < 0) a->cy = 0; a->wrap_pend = 0; break;
    case 'B': a->cy += n; if (a->cy >= a->rows) a->cy = a->rows - 1; a->wrap_pend = 0; break;
    case 'C': a->cx += n; if (a->cx >= a->cols) a->cx = a->cols - 1; a->wrap_pend = 0; break;
    case 'D': a->cx -= n; if (a->cx < 0) a->cx = 0; a->wrap_pend = 0; break;
    case 'E': a->cx = 0; a->cy += n; if (a->cy >= a->rows) a->cy = a->rows - 1; a->wrap_pend = 0; break;
    case 'F': a->cx = 0; a->cy -= n; if (a->cy < 0) a->cy = 0; a->wrap_pend = 0; break;
    case 'H': case 'f': {
        int row = p[0] ? p[0] : 1, col = (np >= 2 && p[1]) ? p[1] : 1;
        a->cy = row - 1; a->cx = col - 1;
        if (a->cy < 0) a->cy = 0; if (a->cy >= a->rows) a->cy = a->rows - 1;
        if (a->cx < 0) a->cx = 0; if (a->cx >= a->cols) a->cx = a->cols - 1;
        a->wrap_pend = 0;
        break;
    }
    case 'J': {
        int m = p[0];
        if (m == 1) {
            for (int y = 0; y < a->cy; y++) term_erase_cells(a, y, 0, a->cols);
            term_erase_cells(a, a->cy, 0, a->cx + 1);
        } else if (m == 2 || m == 3) {
            for (int y = 0; y < a->rows; y++) term_erase_cells(a, y, 0, a->cols);
            if (m == 3) { a->sb_count = 0; a->view = 0; }
        } else {
            term_erase_cells(a, a->cy, a->cx, a->cols);
            for (int y = a->cy + 1; y < a->rows; y++) term_erase_cells(a, y, 0, a->cols);
        }
        a->wrap_pend = 0;
        break;
    }
    case 'K': {
        int m = p[0];
        int x0 = (m == 1 || m == 2) ? 0 : a->cx;
        int x1 = (m == 1) ? a->cx + 1 : a->cols;
        term_erase_cells(a, a->cy, x0, x1);
        a->wrap_pend = 0;
        break;
    }
    case 'L':
        if (a->cy >= top && a->cy <= bot)
            for (int k = 0; k < n; k++) {
                for (int r = bot; r > a->cy; r--) {
                    memcpy(a->grid[r], a->grid[r-1], a->cols);
                    memcpy(a->gcol[r], a->gcol[r-1], a->cols);
                    memcpy(a->gbg[r],  a->gbg[r-1],  a->cols);
                }
                grid_blank_row(a, a->cy);
            }
        break;
    case 'M':
        if (a->cy >= top && a->cy <= bot)
            for (int k = 0; k < n; k++) {
                for (int r = a->cy; r < bot; r++) {
                    memcpy(a->grid[r], a->grid[r+1], a->cols);
                    memcpy(a->gcol[r], a->gcol[r+1], a->cols);
                    memcpy(a->gbg[r],  a->gbg[r+1],  a->cols);
                }
                grid_blank_row(a, bot);
            }
        break;
    case 'P': {
        int cnt = n; if (cnt > a->cols - a->cx) cnt = a->cols - a->cx;
        for (int x = a->cx; x < a->cols - cnt; x++) {
            a->grid[a->cy][x] = a->grid[a->cy][x + cnt];
            a->gcol[a->cy][x] = a->gcol[a->cy][x + cnt];
            a->gbg[a->cy][x]  = a->gbg[a->cy][x + cnt];
        }
        term_erase_cells(a, a->cy, a->cols - cnt, a->cols);
        break;
    }
    case '@': {
        int cnt = n; if (cnt > a->cols - a->cx) cnt = a->cols - a->cx;
        for (int x = a->cols - 1; x >= a->cx + cnt; x--) {
            a->grid[a->cy][x] = a->grid[a->cy][x - cnt];
            a->gcol[a->cy][x] = a->gcol[a->cy][x - cnt];
            a->gbg[a->cy][x]  = a->gbg[a->cy][x - cnt];
        }
        term_erase_cells(a, a->cy, a->cx, a->cx + cnt);
        break;
    }
    case 'X':
        term_erase_cells(a, a->cy, a->cx, a->cx + n);
        break;
    case 'S': for (int k = 0; k < n; k++) grid_scroll(a);  break;
    case 'T': for (int k = 0; k < n; k++) grid_rscroll(a); break;
    case 'r': {
        int t = p[0] ? p[0] : 1;
        int b = (np >= 2 && p[1]) ? p[1] : a->rows;
        if (t < 1) t = 1;
        if (b > a->rows) b = a->rows;
        if (t >= b) { a->sr_top = 0; a->sr_bot = 0; }
        else { a->sr_top = t - 1; a->sr_bot = b - 1; }
        a->cx = 0; a->cy = sr_topr(a); a->wrap_pend = 0;
        break;
    }
    case 's':
        a->sv_cx = a->cx; a->sv_cy = a->cy; a->sv_col = a->curcol; a->sv_bg = a->curbg;
        a->sv_bold = a->sgr_bold; a->sv_inv = a->sgr_inv; a->sv_valid = 1;
        break;
    case 'u':
        if (a->sv_valid) {
            a->cx = a->sv_cx; a->cy = a->sv_cy; a->curcol = a->sv_col; a->curbg = a->sv_bg;
            a->sgr_bold = a->sv_bold; a->sgr_inv = a->sv_inv;
            if (a->cx >= a->cols) a->cx = a->cols - 1;
            if (a->cy >= a->rows) a->cy = a->rows - 1;
            a->wrap_pend = 0;
        }
        break;
    case 'n': {
        if (p[0] == 6) {
            char b[16]; char rr[8], cc[8];
            term_num(rr, a->cy + 1); term_num(cc, a->cx + 1);
            int k = 0; b[k++] = 0x1B; b[k++] = '[';
            for (int i = 0; rr[i]; i++) b[k++] = rr[i];
            b[k++] = ';';
            for (int i = 0; cc[i]; i++) b[k++] = cc[i];
            b[k++] = 'R'; b[k] = 0;
            term_reply(a, b);
        } else if (p[0] == 5) term_reply(a, "\x1b[0n");
        break;
    }
    case 'c':
        term_reply(a, "\x1b[?6c");
        break;
    default: break;
    }
    a->gdirty = 1;
}

void app_write_to(app_t *dest, const char *buf, unsigned len) {
    struct app *a = (struct app *)dest;
    if (!a || !a->used) return;
    if (!a->out_announced) {
        a->out_announced = 1;
        kprintf("[app] a Linux child's stdout is going to the window of pid %d\n", a->pid);
    }
    { extern int g_lx_out_log; if (g_lx_out_log) console_write_n(buf, len); }
    {   static int said_first, said_alt;
        extern unsigned long g_claude_exec_ms;
        if (len > 0 && (!said_first || !said_alt)) {
            const char *exe = app_exe_str(a);
            int is_tui = 0;
            if (exe) for (int i = 0; exe[i]; i++)
                if (exe[i] == 'c' && exe[i+1] == 'l' && exe[i+2] == 'a' &&
                    exe[i+3] == 'u' && exe[i+4] == 'd' && exe[i+5] == 'e') { is_tui = 1; break; }
            if (is_tui && !said_first) {
                said_first = 1;
                kprintf("[claude] FIRST OUTPUT at %lu ms since boot (%lu ms after launch)\n",
                        (unsigned long)timer_ms(),
                        g_claude_exec_ms ? (unsigned long)timer_ms() - g_claude_exec_ms : 0ul);
            }
        }
    }
    grid_write(a, buf, len);
}

void app_arm_next_spawn(app_t *dest, int ppid) {
    g_pend_out_to = (struct app *)dest;
    g_pend_parent = ppid;
}

int app_open_console_alias(void) {
    struct app *a = cur();
    if (!a) return -1;
    fdt_take();
    for (int fd = 0; fd < APP_NFD; fd++) {
        if (a->fd[fd].used) continue;
        a->fd[fd].used = 1; a->fd[fd].type = 14; a->fd[fd].obj = 0;
        a->fd[fd].off = 0; a->fd[fd].cloexec = 0; a->fd[fd].nonblock = 0;
        fdt_give();
        return fd;
    }
    fdt_give();
    return -1;
}

void app_count_lx_syscall(unsigned long nr) {
    struct app *a = cur();
    if (!a) return;
    a->lxcalls++;
    if (nr < LX_SYSHIST_N) a->syshist[nr]++;
}
void app_lx_syshist_dump(app_t *ap, int want) {
    struct app *a = (struct app *)ap;
    if (!a || !a->used) return;
    unsigned long total = 0;
    for (int i = 0; i < LX_SYSHIST_N; i++) total += (unsigned long)(a->syshist[i] - a->syshist_seen[i]);
    kprintf("[syshist] pid %d '%s': %lu call(s) since the last sample, %luK free of %luK\n",
            a->pid, a->title ? a->title : "?", total,
            (unsigned long)(pmm_free_bytes() >> 10), (unsigned long)(pmm_total_bytes() >> 10));
    for (int n = 0; n < want; n++) {
        int best = -1; unsigned long bestv = 0;
        for (int i = 0; i < LX_SYSHIST_N; i++) {
            unsigned long d = (unsigned long)(a->syshist[i] - a->syshist_seen[i]);
            if (d > bestv) { bestv = d; best = i; }
        }
        if (best < 0) break;
        kprintf("[syshist]   %6lu x syscall %d (%s)\n", bestv, best, lx_syscall_name(best));
        a->syshist_seen[best] = a->syshist[best];
    }
    for (int i = 0; i < LX_SYSHIST_N; i++) a->syshist_seen[i] = a->syshist[i];
    if (total && total < 400) lx_trace_dump_pid("this sample", 24, a->pid);
}

void app_net_stall_watch(void) {
    static unsigned long seen; static uint64_t next; static int told;
    if (!g_net_trace) return;
    uint64_t now = timer_ms();
    if (now < next) return;
    next = now + 5000;
    if (g_net_calls != seen) { seen = g_net_calls; told = 0; return; }
    if (told) return;
    for (int i = 0; i < MAX_APPS; i++) {
        if (!apps[i].used || apps[i].exited || !apps[i].lxcalls) continue;
        int nsock = 0;
        for (int fd = 0; fd < APP_NFD; fd++)
            if (apps[i].fd[fd].used && apps[i].fd[fd].type == 10) nsock++;
        if (!nsock) continue;
        told = 1;
        kprintf("[nettrace] pid %d has %d open socket(s) and has not touched one in 5s "
                "-- what it is doing instead:\n", apps[i].pid, nsock);
        lx_trace_dump_last("the quiet socket", 0);
        for (int fd = 0; fd < APP_NFD; fd++)
            if (apps[i].fd[fd].used && apps[i].fd[fd].type == 6)
                app_epoll_dump_of((app_t *)&apps[i], fd);
        app_dump_threads(apps[i].pid);
        return;
    }
}

const char *g_lx_env_cmdline[LX_ENV_CMDLINE];

int g_lx_keytrace;
int g_lx_syshist;

void app_stall_watchdog(void) {
    static uint64_t next_check;
    uint64_t now = timer_ms();
    if (now < next_check) return;
    next_check = now + 15000;
    if (g_lx_syshist)
        for (int i = 0; i < MAX_APPS; i++)
            if (apps[i].used && !apps[i].exited && apps[i].lxcalls)
                app_lx_syshist_dump((app_t *)&apps[i], 8);
    for (int i = 0; i < MAX_APPS; i++) {
        struct app *a = &apps[i];
        if (!a->used || a->exited || !a->lxcalls) continue;
        unsigned long made = a->lxcalls - a->lxcalls_seen;
        a->lxcalls_seen = a->lxcalls;
        if (made >= 8) { a->stall_ticks = 0; a->stall_told = 0; continue; }
        if (++a->stall_ticks < 3 || a->stall_told) continue;
        a->stall_told = 1;
        kprintf("[stall] pid %d '%s' has made no syscall in 45s (%lu total) -- threads:\n",
                a->pid, a->title ? a->title : "?", a->lxcalls);
        kprintf("[stall]   main state=%d wchan=%lx\n",
                a->task ? (int)a->task->state : -1,
                a->task ? (unsigned long)a->task->wchan : 0UL);
        task_report_why_idle(a->task);
        for (int k = 0; k < APP_MAXTHREAD; k++)
            if (a->thr[k]) {
                kprintf("[stall]   thread %d state=%d wchan=%lx wake_pending=%d\n",
                        a->thr[k]->id, (int)a->thr[k]->state,
                        (unsigned long)a->thr[k]->wchan, a->thr[k]->wake_pending);
                if (a->thr[k]->state == TASK_READY) task_report_why_idle(a->thr[k]);
            }
        app_futex_dump();
        lx_trace_dump_pid("the stall", 40, a->pid);
    }
}

app_t *app_out_to_of(app_t *a) { return a ? (app_t *)((struct app *)a)->out_to : 0; }

int app_pid_of(app_t *a) { return a ? ((struct app *)a)->pid : 0; }

void app_set_out_to(int pid, app_t *dest) {
    for (int i = 0; i < MAX_APPS; i++)
        if (apps[i].used && apps[i].pid == pid) { apps[i].out_to = (struct app *)dest; return; }
}
int app_last_spawn_pid(void) { return g_last_spawn_pid; }

uint64_t g_pf_count, g_pf_cycles, g_pf_repaired;

uint64_t g_flt_major, g_flt_minor, g_flt_cow, g_flt_other;
unsigned long g_flt_cow_shared;
unsigned long g_fill_distrust;
unsigned long g_fill_exec_refused;
unsigned long g_fill_exec_hole;
unsigned long g_fill_cachedrop, g_fill_cachedrop_ok;
void app_fault_kinds(uint64_t *maj, uint64_t *min, uint64_t *cow, uint64_t *spur, uint64_t *other) {
    extern unsigned long g_spurious_faults;
    if (maj)   *maj   = g_flt_major;
    if (min)   *min   = g_flt_minor;
    if (cow)   *cow   = g_flt_cow;
    if (spur)  *spur  = g_spurious_faults;
    if (other) *other = g_flt_other;
}

static void protnote_report(uint64_t start);
static void relro_watch_report(uint64_t addr);
static uint64_t flt_io_begin(void);
static void flt_io_end(uint64_t fl);
static int  fault_file_compare(const char *path, uint64_t fo, uint64_t addr, const char *what);

void app_describe_fault_addr(uint64_t cr2) {
    struct app *a = cur();
    uint64_t page = cr2 & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t pte = vmm_pte_raw(page);
    kprintf("[fault] the faulting page %lx: pte=%lx (present=%d write=%d user=%d cow=%d) phys=%lx refs=%d\n",
            page, pte, !!(pte & PTE_PRESENT), !!(pte & PTE_WRITABLE), !!(pte & PTE_USER),
            !!(pte & PTE_COW), pte & 0x000FFFFFFFFFF000ull,
            (pte & PTE_PRESENT) ? pmm_refcount(pte & 0x000FFFFFFFFFF000ull) : -1);
    if (!a) return;
    uint64_t fl = vma_lock(a);
    int found = 0;
    for (int i = 0; i < a->nvma; i++) {
        if (!a->vma[i].len) continue;
        if (page < a->vma[i].start || page >= a->vma[i].start + a->vma[i].len) continue;
        kprintf("[fault]   inside vma[%d] %lx-%lx prot=%d%s%s '%s' +%lx (%lu file bytes valid), "
                "created by app.c:%u\n",
                i, a->vma[i].start, a->vma[i].start + a->vma[i].len, a->vma[i].prot,
                a->vma[i].file_backed ? " file" : "", a->vma[i].shared ? " shared" : "",
                a->vma[i].file_backed ? vma_path(a, i) : "anon",
                a->vma[i].foff, a->vma[i].fvalid, a->vma[i].oline);
        protnote_report(a->vma[i].start);
        relro_watch_report(cr2);
        {   int cover = 0, first = -1, second = -1;
            for (int j = 0; j < a->nvma; j++) {
                if (!a->vma[j].len) continue;
                if (cr2 < a->vma[j].start || cr2 >= a->vma[j].start + a->vma[j].len) continue;
                cover++;
                if (first < 0) first = j; else if (second < 0) second = j;
            }
            if (cover != 1)
                kprintf("[fault]   ** %d VMAs COVER THIS ADDRESS (vma[%d] %lx+%lx and vma[%d] "
                        "%lx+%lx). Two allocations share it, so a pointer into one is a pointer "
                        "into the other. **\n",
                        cover, first,
                        first >= 0 ? (unsigned long)a->vma[first].start : 0,
                        first >= 0 ? (unsigned long)a->vma[first].len : 0, second,
                        second >= 0 ? (unsigned long)a->vma[second].start : 0,
                        second >= 0 ? (unsigned long)a->vma[second].len : 0);
        }
        if (a->vma[i].file_backed && !(a->vma[i].prot & VMA_PROT_WRITE)) {
            char fp2[VFS_PATH_MAX];
            const char *sp = vma_path(a, i); unsigned k = 0;
            for (; sp && sp[k] && k < sizeof(fp2) - 1; k++) fp2[k] = sp[k];
            fp2[k] = 0;
            uint64_t fo2 = (cr2 & ~(uint64_t)0xF) - a->vma[i].start + a->vma[i].foff;
            int r = fault_file_compare(fp2, fo2, cr2 & ~(uint64_t)0xF, "RELRO/data");
            if (r == 1)
                kprintf("[fault]   ** THE RELOCATIONS INTO THIS PAGE ARE MISSING: it is byte "
                        "identical to the file, so ld.so's writes here were LOST. An "
                        "unrelocated GOT slot holds a link-time value, which is how a call "
                        "lands inside a read-only segment. **\n");
        }
        found = 1; break;
    }
    vma_unlock(a, fl);
    if (!found) kprintf("[fault]   in NO VMA of this process (%d vmas)\n", a->nvma);
}

#define FILL_SLOTS 8192
enum { FILL_ANON = 0, FILL_FILE, FILL_READAHEAD, FILL_COW, FILL_HUGE, FILL_UFFD };
static const char *const fill_kind_name[] = {
    "demand-ZERO (anonymous)", "read from the file", "readahead from the file",
    "copy-on-write copy", "2 MiB demand-zero hugepage", "userfaultfd copy"
};
static struct fillrec {
    uint64_t va, foff, fvalid;
    unsigned long want;
    long got;
    int tid;
    unsigned char kind, used;
} g_fill[FILL_SLOTS];

static void fill_note(uint64_t va, unsigned char kind, uint64_t foff,
                      uint64_t fvalid, unsigned long want, long got) {
    struct fillrec *f = &g_fill[(va >> 12) & (FILL_SLOTS - 1)];
    f->va = va; f->kind = kind; f->foff = foff; f->fvalid = fvalid;
    f->want = want; f->got = got; f->tid = task_current_id(); f->used = 1;
}

#define PROTN_SLOTS 2048
static struct protnote {
    uint64_t start, len;
    uint64_t arg_addr, arg_len;
    unsigned char prot, who, used;
    int tid;
} g_protn[PROTN_SLOTS];

static void protnote(uint64_t start, uint64_t len, unsigned char prot, unsigned char who,
                     uint64_t arg_addr, uint64_t arg_len) {
    struct protnote *p = &g_protn[(start >> 12) & (PROTN_SLOTS - 1)];
    p->start = start; p->len = len; p->prot = prot; p->who = who;
    p->arg_addr = arg_addr; p->arg_len = arg_len; p->tid = task_current_id(); p->used = 1;
}

static int fault_file_compare(const char *path, uint64_t fo, uint64_t addr, const char *what) {
    uint64_t p0 = addr & ~(uint64_t)0xFFF, p1 = (addr + 15) & ~(uint64_t)0xFFF;
    if (!(vmm_pte_raw(p0) & PTE_PRESENT) || !(vmm_pte_raw(p1) & PTE_PRESENT)) {
        kprintf("[fault] %s check at %lx: SKIPPED -- the page is not present, so there are no "
                "bytes in memory to compare\n", what, addr);
        return 0;
    }
    unsigned char disk[16];
    uint64_t fl = flt_io_begin();
    long got = vfs_pread(path, disk, sizeof(disk), fo);
    flt_io_end(fl);
    if (got != (long)sizeof(disk)) {
        extern const char *ext2_pread_why(void);
        extern const char *blockdev_fail_why(void);
        extern const char *ata_fail_stage_name(void);
        extern void blockdev_fail_operands(int *dev, uint64_t *lba, uint32_t *count, uint64_t *cap);
        extern unsigned long g_e2_bad_ptrs, g_ata_drained_sectors;
        extern unsigned int  g_e2_bad_ptr_val, g_e2_blocks_count;
        extern int           g_e2_bad_ptr_level;
        extern unsigned long g_e2_vstart, g_e2_bad_itable, g_e2_bad_groups;
        extern unsigned int  g_e2_bad_itable_val;
        extern unsigned long g_e2_itable_reread, g_e2_itable_differed, g_e2_itable_secondgood;
        extern unsigned int  g_e2_bad_itable_2nd;
        extern unsigned long g_e2_sb_readfail, g_e2_sb_badmagic, g_e2_sb_badfield;
        extern unsigned long g_e2_sb_retried, g_e2_sb_retry_ok;
        extern unsigned int  g_e2_sb_sawmagic;
        int bdev = -1; uint64_t bdlba = 0, bdcap = 0; uint32_t bdcnt = 0;
        blockdev_fail_operands(&bdev, &bdlba, &bdcnt, &bdcap);
        kprintf("[fault] %s check at %lx: THE READ FAILED -- %s at offset %lx returned %ld.\n"
                "[fault]   ext2: %s | block: %s (dev %d lba %lu count %u cap %lu) | ata: %s\n"
                "[fault]   bad block pointers rejected %lu (last %lu at indirect level %d; the "
                "filesystem has %lu blocks; the volume's start LBA was %lu), stale sectors "
                "drained %lu\n"
                "[fault]   inode tables rejected %lu (last %lu), out-of-range groups %lu\n"
                "[fault]   THE RE-READ (M2219): %lu rejection(s) read the same sector again, %lu "
                "came back DIFFERENT, %lu came back VALID (last second value %lu). Different "
                "means the storage path handed back another sector's bytes; same means the "
                "block number we computed was wrong.\n",
                what, addr, path, (unsigned long)fo, got,
                ext2_pread_why(), blockdev_fail_why(), bdev, (unsigned long)bdlba, bdcnt,
                (unsigned long)bdcap, ata_fail_stage_name(),
                g_e2_bad_ptrs, (unsigned long)g_e2_bad_ptr_val, g_e2_bad_ptr_level,
                (unsigned long)g_e2_blocks_count, g_e2_vstart, g_ata_drained_sectors,
                g_e2_bad_itable, (unsigned long)g_e2_bad_itable_val, g_e2_bad_groups,
                g_e2_itable_reread, g_e2_itable_differed, g_e2_itable_secondgood,
                (unsigned long)g_e2_bad_itable_2nd,
                g_e2_sb_readfail, g_e2_sb_badmagic, (unsigned)g_e2_sb_sawmagic, g_e2_sb_badfield,
                g_e2_sb_retried, g_e2_sb_retry_ok);
        return 0;
    }
    const unsigned char *mem = (const unsigned char *)addr;
    static const char hx[] = "0123456789abcdef";
    char ml[16 * 3 + 1], dl[16 * 3 + 1];
    int same = 1;
    for (int b = 0; b < 16; b++) {
        ml[b*3] = ' '; ml[b*3+1] = hx[mem[b] >> 4];  ml[b*3+2] = hx[mem[b] & 15];
        dl[b*3] = ' '; dl[b*3+1] = hx[disk[b] >> 4]; dl[b*3+2] = hx[disk[b] & 15];
        if (mem[b] != disk[b]) same = 0;
    }
    ml[48] = dl[48] = 0;
    kprintf("[fault] %s check at %lx: memory%s\n"
            "[fault]   (same page)          file%s   -- %s\n",
            what, addr, ml, dl,
            same ? "IDENTICAL to the file"
                 : "DIFFERS from the file (it has been written since it was mapped)");
    return same ? 1 : 2;
}

#define RELRO_WATCH_PAGES 4096
static struct {
    uint64_t start, len;
    unsigned h[RELRO_WATCH_PAGES];
    unsigned char present[RELRO_WATCH_PAGES];
    int npages, tid;
} g_rw;

static unsigned relro_hash_page(const unsigned char *p) {
    unsigned h = 2166136261u;
    for (int i = 0; i < PAGE_SIZE; i += 8) { h ^= p[i]; h *= 16777619u; }
    return h ? h : 1u;
}

static void relro_watch(uint64_t start, uint64_t len) {
    if (len < (64u << 10)) return;
    int n = (int)(len / PAGE_SIZE);
    if (n > RELRO_WATCH_PAGES) n = RELRO_WATCH_PAGES;
    g_rw.start = start; g_rw.len = (uint64_t)n * PAGE_SIZE;
    g_rw.npages = n; g_rw.tid = task_current_id();
    unsigned long zero = 0, total = 0, resident = 0;
    for (int i = 0; i < n; i++) {
        uint64_t va = start + (uint64_t)i * PAGE_SIZE;
        if (vmm_pte_raw(va) & PTE_PRESENT) {
            g_rw.present[i] = 1;
            g_rw.h[i] = relro_hash_page((const unsigned char *)va);
            resident++;
            const uint64_t *w = (const uint64_t *)va;
            for (int k = 0; k < (int)(PAGE_SIZE / 8); k++) { total++; if (!w[k]) zero++; }
        } else {
            g_rw.present[i] = 0;
            g_rw.h[i] = 0;
        }
    }
    kprintf("[relro] %lx+%lx made read-only by tid %d: %lu of %d pages resident, %lu of %lu "
            "8-byte words are ZERO\n",
            (unsigned long)start, (unsigned long)g_rw.len, g_rw.tid, resident, n, zero, total);
}

static void relro_watch_report(uint64_t addr) {
    if (!g_rw.npages || addr < g_rw.start || addr >= g_rw.start + g_rw.len) return;
    int i = (int)((addr - g_rw.start) / PAGE_SIZE);
    uint64_t va = g_rw.start + (uint64_t)i * PAGE_SIZE;
    if (!g_rw.present[i]) {
        kprintf("[fault]   this page was NOT RESIDENT when the range was made read-only, so its "
                "contents are not being watched -- it was filled from the file afterwards\n");
        return;
    }
    if (!(vmm_pte_raw(va) & PTE_PRESENT)) {
        kprintf("[fault]   this page WAS resident when the range was made read-only and is NOT "
                "resident now -- it has been unmapped from under a read-only mapping\n");
        return;
    }
    unsigned now = relro_hash_page((const unsigned char *)va);
    if (now == g_rw.h[i])
        kprintf("[fault]   this page is UNCHANGED since the range was made read-only (tid %d). "
                "Whatever is wrong in it was already wrong then, so it is a relocation that was "
                "computed wrong or never applied -- not a lost write.\n", g_rw.tid);
    else
        kprintf("[fault]   ** THIS PAGE HAS CHANGED since the range was made READ-ONLY by tid %d "
                "(hash %x, now %x). Nothing in the program can have written it. The kernel lost "
                "or replaced the page. **\n", g_rw.tid, g_rw.h[i], now);
}

unsigned long g_mmap_postfail;
unsigned long g_mmap_postraced;
void app_mmap_postcheck(uint64_t base, uint64_t len, int prot, const char *how) {
    struct app *a = cur();
    if (!a || !base || !len) return;
    uint8_t want = (uint8_t)(prot & 0x7);
    uint64_t fl = vma_lock(a);
    int found = -1;
    for (int i = 0; i < a->nvma; i++) {
        if (!a->vma[i].len) continue;
        if (base < a->vma[i].start || base >= a->vma[i].start + a->vma[i].len) continue;
        found = i; break;
    }
    int bad = 0; uint64_t vs = 0, vl = 0; uint8_t vp = 0;
    if (found < 0) bad = 1;
    else {
        vs = a->vma[found].start; vl = a->vma[found].len; vp = a->vma[found].prot;
        if (base + len > vs + vl) bad = 2;
        else if (vp != want)      bad = 3;
    }
    vma_unlock(a, fl);
    if (!bad) return;
    int raced = 0;
    if (bad == 2) {
        uint64_t hole = vs + vl;
        uint64_t f2 = vma_lock(a);
        for (int i = 0; i < a->nvma; i++) {
            if (!a->vma[i].len) continue;
            if (hole >= a->vma[i].start && hole < a->vma[i].start + a->vma[i].len) { raced = 1; break; }
        }
        vma_unlock(a, f2);
    }
    if (raced) { g_mmap_postraced++; return; }
    g_mmap_postfail++;
    if (g_mmap_postfail <= 8)
        kprintf("[mmap] ** POSTCONDITION FAILED (%s): returned %lx for len %lx prot %d, but %s "
                "(vma %lx+%lx prot %d), and the bytes past it belong to NO mapping. The caller's "
                "first write past %lx will fault. **\n",
                how, (unsigned long)base, (unsigned long)len, want,
                bad == 1 ? "NO VMA covers it" :
                bad == 2 ? "the VMA is SHORTER than the request" :
                           "the VMA's protection is not the one requested",
                (unsigned long)vs, (unsigned long)vl, vp, (unsigned long)(vs + vl));
}

int app_memfd_mapper_at(int mfd, unsigned long off, uint64_t *out_va, uint64_t *out_phys) {
    struct app *me = cur();
    for (int p = 0; p < MAX_APPS; p++) {
        struct app *a = &apps[p];
        if (a == me || !a->used || !a->cr3) continue;
        uint64_t fl = vma_lock(a);
        uint64_t va = 0;
        for (int i = 0; i < a->nvma; i++)
            if (a->vma[i].len && a->vma[i].mfd == mfd) { va = a->vma[i].start; break; }
        vma_unlock(a, fl);
        if (!va) continue;
        if (out_va) *out_va = va + off;
        if (out_phys) *out_phys = vmm_translate_in(a->cr3, va + off);
        return a->pid;
    }
    return -1;
}

void app_protnote_mmap(uint64_t start, uint64_t len, int prot) {
    protnote(start, len, (unsigned char)(prot & 0x7), 1, start, len);
}

static void protnote_report(uint64_t start) {
    struct protnote *p = &g_protn[(start >> 12) & (PROTN_SLOTS - 1)];
    if (!p->used || p->start != start) {
        int found = -1;
        for (int i = 0; i < PROTN_SLOTS; i++) {
            struct protnote *q = &g_protn[i];
            if (!q->used || !q->arg_len) continue;
            if (start >= q->arg_addr && start < q->arg_addr + q->arg_len) { found = i; break; }
        }
        if (found < 0) {
            kprintf("[fault]   no call recorded for this mapping, and none whose range "
                    "CONTAINS it -- so its protection is the one it was created with\n");
            return;
        }
        struct protnote *q = &g_protn[found];
        static const char *const who[] = { "?", "mmap", "mprotect", "a VMA split" };
        kprintf("[fault]   ** a %s by tid %d DID cover this address -- it asked for prot %d over "
                "%lx+%lx, and the mapping that faulted (%lx) is inside that range but did NOT "
                "get it. The call was recorded against %lx+%lx. **\n",
                who[q->who < 4 ? q->who : 0], q->tid, q->prot,
                (unsigned long)q->arg_addr, (unsigned long)q->arg_len, (unsigned long)start,
                (unsigned long)q->start, (unsigned long)q->len);
        return;
    }
    static const char *const who[] = { "?", "mmap", "mprotect", "a VMA split" };
    kprintf("[fault]   its protection (%d) was last set by %s, tid %d, for the range "
            "%lx+%lx (this mapping is %lx+%lx)\n",
            p->prot, who[p->who < 4 ? p->who : 0], p->tid,
            (unsigned long)p->arg_addr, (unsigned long)p->arg_len,
            (unsigned long)p->start, (unsigned long)p->len);
}

static void fill_report(uint64_t va) {
    struct fillrec *f = &g_fill[(va >> 12) & (FILL_SLOTS - 1)];
    if (!f->used || f->va != (va & ~(uint64_t)0xFFF)) {
        kprintf("[fault]   no fill record for page %lx -- either it was filled longer ago than "
                "the last 32 MiB of faulted address space, or NOTHING IN THIS KERNEL EVER "
                "FILLED IT\n", va & ~(uint64_t)0xFFF);
        return;
    }
    kprintf("[fault]   this page was filled by: %s, tid %d, file offset %lx, fvalid %lu, "
            "wanted %lu, got %ld\n",
            fill_kind_name[f->kind < 6 ? f->kind : 0], f->tid,
            (unsigned long)f->foff, (unsigned long)f->fvalid, f->want, f->got);
}

static uint64_t flt_io_begin(void);
static void flt_io_end(uint64_t fl);

static uint64_t flt_io_begin(void) {
    uint64_t fl; __asm__ volatile("pushfq; pop %0" : "=r"(fl) :: "memory");
    __asm__ volatile("sti");
    return fl;
}
static void flt_io_end(uint64_t fl) {
    __asm__ volatile("push %0; popfq" : : "r"(fl) : "memory", "cc");
}

static int elf_vaddr_of_file_off(const char *path, uint64_t fo, uint64_t *out) {
    unsigned char eh[64];
    if (!path) return 0;
    uint64_t iofl = flt_io_begin();
    int rc = (vfs_pread(path, eh, sizeof(eh), 0) == (long)sizeof(eh));
    flt_io_end(iofl);
    if (!rc) return 0;
    if (eh[0] != 0x7f || eh[1] != 'E' || eh[2] != 'L' || eh[3] != 'F' || eh[4] != 2)
        return 0;
    uint64_t phoff = *(uint64_t *)(eh + 0x20);
    unsigned phentsize = *(uint16_t *)(eh + 0x36);
    unsigned phnum = *(uint16_t *)(eh + 0x38);
    if (phentsize < 56 || phnum > 64) return 0;
    for (unsigned n = 0; n < phnum; n++) {
        unsigned char ph[56];
        iofl = flt_io_begin();
        rc = (vfs_pread(path, ph, sizeof(ph), phoff + (uint64_t)n * phentsize) == (long)sizeof(ph));
        flt_io_end(iofl);
        if (!rc) return 0;
        if (*(uint32_t *)(ph + 0) != 1) continue;
        uint64_t off = *(uint64_t *)(ph + 0x08);
        uint64_t vad = *(uint64_t *)(ph + 0x10);
        uint64_t fsz = *(uint64_t *)(ph + 0x20);
        if (fo >= off && fo < off + fsz) { *out = vad + (fo - off); return 1; }
    }
    return 0;
}

int g_fault_vaddr_test = 0;
unsigned long g_fill_unlinked;

void app_fault_vaddr_selftest(void) {
    if (!g_fault_vaddr_test) return;
    static const char *lib = "/disk2/usr/lib64/firefox/libxul.so";
    uint64_t fo = 0x8cbc3a0, va = 0;
    if (!elf_vaddr_of_file_off(lib, fo, &va)) {
        kprintf("FAULTVADDR: FAILED -- could not resolve %s file offset %lx\n", lib, fo);
        return;
    }
    kprintf("FAULTVADDR: %s fileoff=%lx vaddr=%lx\n", lib, fo, va);
}

void app_describe_addr(uint64_t addr) {
    struct app *a = cur();
    if (!a) return;
    uint64_t fl = vma_lock(a);
    for (int i = 0; i < a->nvma; i++) {
        if (!a->vma[i].len) continue;
        if (addr < a->vma[i].start || addr >= a->vma[i].start + a->vma[i].len) continue;
        uint64_t fo = addr - a->vma[i].start + a->vma[i].foff;
        char pbuf[VFS_PATH_MAX];
        {
            const char *sp = a->vma[i].file_backed ? vma_path(a, i) : "anon";
            unsigned k = 0;
            for (; sp && sp[k] && k < sizeof(pbuf) - 1; k++) pbuf[k] = sp[k];
            pbuf[k] = 0;
        }
        const char *path = pbuf;
        int prot = a->vma[i].prot;
        uint64_t vstart = a->vma[i].start, vend = a->vma[i].start + a->vma[i].len;
        int fb = a->vma[i].file_backed;
        vma_unlock(a, fl);
        uint64_t had_if = 0;
        __asm__ volatile("pushfq; pop %0" : "=r"(had_if) :: "memory");
        __asm__ volatile("sti");
        uint64_t va = 0;
        if (fb && elf_vaddr_of_file_off(path, fo, &va))
            kprintf("[fault] %lx is in %s, file offset %lx = library vaddr %lx "
                    "(objdump --start-address=0x%lx) (mapping %lx-%lx prot=%d)\n",
                    addr, path, fo, va, va, vstart, vend, prot);
        else
            kprintf("[fault] %lx is in %s + %lx (FILE offset, not a vaddr) "
                    "(mapping %lx-%lx prot=%d)\n",
                    addr, path, fo, vstart, vend, prot);
        if (fb && !(prot & 2)) {
            uint64_t p0 = addr & ~(uint64_t)0xFFF, p1 = (addr + 15) & ~(uint64_t)0xFFF;
            if ((vmm_pte_raw(p0) & PTE_PRESENT) && (vmm_pte_raw(p1) & PTE_PRESENT)) {
                unsigned char disk[16];
                uint64_t ckfl = flt_io_begin();
                long ckn = vfs_pread(path, disk, sizeof(disk), fo);
                flt_io_end(ckfl);
                if (ckn == (long)sizeof(disk)) {
                    const unsigned char *mem = (const unsigned char *)addr;
                    static const char hx[] = "0123456789abcdef";
                    char ml[16 * 3 + 1], dl[16 * 3 + 1];
                    int same = 1;
                    for (int b = 0; b < 16; b++) {
                        ml[b*3] = ' '; ml[b*3+1] = hx[mem[b] >> 4];  ml[b*3+2] = hx[mem[b] & 15];
                        dl[b*3] = ' '; dl[b*3+1] = hx[disk[b] >> 4]; dl[b*3+2] = hx[disk[b] & 15];
                        if (mem[b] != disk[b]) same = 0;
                    }
                    ml[48] = dl[48] = 0;
                    kprintf("[fault] code check at %lx: memory%s\n"
                            "[fault]                  file%s   -- %s\n",
                            addr, ml, dl,
                            same ? "IDENTICAL, so the mapping is intact and the fault is "
                                   "NOT corrupted code"
                                 : "*** DIFFER: this read-only mapping does not match "
                                   "its file ***");
                    if (!same) fill_report(addr);
                }
            }
        }
        if (!(had_if & 0x200)) __asm__ volatile("cli");
        return;
    }
    vma_unlock(a, fl);
    kprintf("[fault] %lx is in no mapping of this process\n", addr);
}

static const char *addr_site(struct app *a, uint64_t addr, uint64_t *out_off, int want_exec) {
    for (int i = 0; i < a->nvma; i++) {
        if (!a->vma[i].len) continue;
        if (addr < a->vma[i].start || addr >= a->vma[i].start + a->vma[i].len) continue;
        if (want_exec && !(a->vma[i].prot & 4)) return 0;
        *out_off = addr - a->vma[i].start + a->vma[i].foff;
        return vma_path(a, i);
    }
    return 0;
}
static void dump_user_site(struct app *a, task_t *t) {
    struct registers *uf = task_uframe(t);
    if (!uf || !uf->rip) return;
    uint64_t off = 0;
    const char *lib = addr_site(a, uf->rip, &off, 0);
    if (lib) kprintf("[app]        at %s + %lx\n", lib, off);
    else     kprintf("[app]        at %lx (no mapping)\n", uf->rip);
    if (!uf->rsp) return;
    int shown = 0;
    for (int w = 0; w < 256 && shown < 4; w++) {
        uint64_t sp = uf->rsp + (uint64_t)w * 8;
        uint64_t ph = vmm_translate_in(a->cr3, sp);
        if (!ph) { if ((sp & 0xFFF) < 8) break; else continue; }
        uint64_t v = *(const volatile uint64_t *)hhdm(ph);
        if (v < 0x10000) continue;
        uint64_t o2 = 0;
        const char *l2 = addr_site(a, v, &o2, 1);
        if (!l2) continue;
        { const char *b = l2; for (const char *q = l2; *q; q++) if (*q == '/') b = q + 1;
          if (b[0]=='l'&&b[1]=='i'&&b[2]=='b'&&b[3]=='c'&&b[4]=='.') continue;
          if (b[0]=='l'&&b[1]=='i'&&b[2]=='b'&&b[3]=='p'&&b[4]=='t') continue; }
        kprintf("[app]        <- %s + %lx\n", l2, o2);
        shown++;
    }
}

void app_dump_threads(int pid) {
    for (int i = 0; i < MAX_APPS; i++) {
        if (!apps[i].used || apps[i].pid != pid) continue;
        struct app *a = &apps[i];
        kprintf("[app] pid %d main '%s' state=%d wchan=%lx\n", pid,
                a->task ? task_name_of(a->task) : "",
                a->task ? (int)a->task->state : -1,
                a->task ? (unsigned long)a->task->wchan : 0UL);
        if (a->task) dump_user_site(a, a->task);
        for (int k = 0; k < APP_MAXTHREAD; k++)
            if (a->thr[k]) {
                kprintf("[app]   thread %d '%s' state=%d wchan=%lx wake_pending=%d\n",
                        a->thr[k]->id, task_name_of(a->thr[k]), (int)a->thr[k]->state,
                        (unsigned long)a->thr[k]->wchan,
                        a->thr[k]->wake_pending);
                dump_user_site(a, a->thr[k]);
            }
        return;
    }
}

int app_state_of(int pid) {
    for (int i = 0; i < MAX_APPS; i++)
        if (apps[i].used && apps[i].pid == pid) {
            if (apps[i].exited) return -1;
            return apps[i].task ? (int)apps[i].task->state : -2;
        }
    return -1;
}

app_t *app_out_to(void) {
    struct app *a = cur();
    return a ? (app_t *)a->out_to : 0;
}

int app_console_size(int *cols, int *rows) {
    struct app *a = cur();
    if (!a) return 0;
    struct app *t = (struct app *)a->out_to;
    if (!t) t = a;
    if (!t || t->cols <= 0 || t->rows <= 0) return 0;
    if (cols) *cols = t->cols;
    if (rows) *rows = t->rows;
    return 1;
}

long app_console_nread(void) {
    struct app *a = cur(); if (!a) return 0;
    struct app *src = a->out_to ? a->out_to : a;
    return (long)iq_count(src);
}

void tui_watch(const char *buf, unsigned len) {
    static const char pat[8] = { 0x1b, '[', '?', '1', '0', '4', '9', 'h' };
    static int st, said;
    extern unsigned long g_claude_exec_ms;
    if (said || !buf) return;
    for (unsigned i = 0; i < len; i++) {
        st = (buf[i] == pat[st]) ? st + 1 : (buf[i] == pat[0] ? 1 : 0);
        if (st == 8) {
            said = 1;
            kprintf("[tui] ALT SCREEN at %lu ms since boot -- TIME TO PROMPT %lu ms "
                    "after the last claude launch\n", (unsigned long)timer_ms(),
                    g_claude_exec_ms ? (unsigned long)timer_ms() - g_claude_exec_ms : 0ul);
            return;
        }
    }
}

void grid_write(struct app *a, const char *buf, unsigned len) {
    tui_watch(buf, len);
    if (!a) return;
    for (unsigned i = 0; i < len; i++) {
        unsigned char ch = (unsigned char)buf[i];
        if (a->esc == 0) {
            if (a->u8need) {
                if ((ch & 0xC0) == 0x80) {
                    a->u8cp = (a->u8cp << 6) | (ch & 0x3F);
                    if (--a->u8need == 0) {
                        unsigned char g = font_cp_to_glyph(a->u8cp);
                        if (g) grid_putc(a, (char)g);
                    }
                    continue;
                }
                a->u8need = 0;
            }
            if (ch == 0x1B) { a->esc = 1; continue; }
            if (ch < 0x80) { grid_putc(a, (char)ch); continue; }
            if ((ch & 0xE0) == 0xC0)      { a->u8cp = ch & 0x1F; a->u8need = 1; }
            else if ((ch & 0xF0) == 0xE0) { a->u8cp = ch & 0x0F; a->u8need = 2; }
            else if ((ch & 0xF8) == 0xF0) { a->u8cp = ch & 0x07; a->u8need = 3; }
        } else if (a->esc == 1) {
            if (ch == '[') { a->esc = 2; a->csilen = 0; a->csipriv = 0; }
            else if (ch == ']') { a->esc = 3; }
            else if (ch == 'P' || ch == '_' || ch == '^' || ch == 'X') a->esc = 5;
            else if (ch == '(' || ch == ')' || ch == '*' || ch == '+' ||
                     ch == '-' || ch == '.' || ch == '/' || ch == '#' || ch == '%') a->esc = 7;
            else if (ch == '7') {
                a->sv_cx = a->cx; a->sv_cy = a->cy; a->sv_col = a->curcol; a->sv_bg = a->curbg;
                a->sv_bold = a->sgr_bold; a->sv_inv = a->sgr_inv; a->sv_valid = 1; a->esc = 0;
            } else if (ch == '8') {
                if (a->sv_valid) {
                    a->cx = a->sv_cx; a->cy = a->sv_cy; a->curcol = a->sv_col; a->curbg = a->sv_bg;
                    a->sgr_bold = a->sv_bold; a->sgr_inv = a->sv_inv;
                    if (a->cx >= a->cols) a->cx = a->cols - 1;
                    if (a->cy >= a->rows) a->cy = a->rows - 1;
                    a->wrap_pend = 0; a->gdirty = 1;
                }
                a->esc = 0;
            }
            else if (ch == 'D') { grid_index(a); a->gdirty = 1; a->esc = 0; }
            else if (ch == 'E') { grid_nl(a); a->gdirty = 1; a->esc = 0; }
            else if (ch == 'M') {
                if (a->cy == sr_topr(a)) grid_rscroll(a); else if (a->cy > 0) a->cy--;
                a->wrap_pend = 0; a->gdirty = 1; a->esc = 0;
            }
            else if (ch == 'c') {
                a->curcol = 0; a->curbg = 0; a->sgr_bold = 0; a->sgr_inv = 0;
                a->sr_top = 0; a->sr_bot = 0; a->no_wrap = 0; a->bracket_paste = 0;
                a->caret_off = 0; a->sv_valid = 0;
                if (a->alt_on) alt_leave(a);
                grid_clear(a);
                a->esc = 0;
            }
            else if (ch == '\\') a->esc = 0;
            else a->esc = 0;
        } else if (a->esc == 3 || a->esc == 5) {
            if (ch == 0x07) a->esc = 0;
            else if (ch == 0x1B) a->esc = (a->esc == 3) ? 4 : 6;
        } else if (a->esc == 4 || a->esc == 6) {
            a->esc = (ch == '\\') ? 0 : (a->esc == 4 ? 3 : 5);
        } else if (a->esc == 7) {
            a->esc = 0;
        } else {
            if (a->csilen == 0 && (ch == '?' || ch == '>' || ch == '<' || ch == '=')) { a->csipriv = (char)ch; }
            else if (ch >= 0x40 && ch <= 0x7E) { ansi_csi(a, (char)ch); a->esc = 0; }
            else if (a->csilen < sizeof(a->csi)) a->csi[a->csilen++] = (char)ch;
        }
    }
}

void app_sys_write(const char *buf, unsigned len) { grid_write(cur(), buf, len); }

static struct app g_termtest;
static int g_tt_pass, g_tt_fail;

static void tt_ck(const char *what, int ok) {
    if (ok) { g_tt_pass++; kprintf("[termtest] ok   %s\n", what); }
    else    { g_tt_fail++; kprintf("[termtest] FAIL %s\n", what); }
}
static void tt_w(const char *s) {
    unsigned n = 0; while (s[n]) n++;
    grid_write(&g_termtest, s, n);
}
static void tt_fresh(void) {
    struct app *a = &g_termtest;
    a->cols = 20; a->rows = 5;
    a->esc = 0; a->csilen = 0; a->csipriv = 0; a->u8need = 0;
    a->curcol = 0; a->curbg = 0; a->sgr_bold = 0; a->sgr_inv = 0;
    a->sr_top = 0; a->sr_bot = 0; a->no_wrap = 0; a->bracket_paste = 0;
    a->caret_off = 0; a->sv_valid = 0; a->alt_on = 0;
    a->ih = a->it = 0; a->paste_len = a->paste_pos = 0;
    a->task = 0;
    grid_clear(a);
}
static int tt_row_is(int r, const char *want) {
    struct app *a = &g_termtest;
    for (int c = 0; want[c]; c++) if (a->grid[r][c] != want[c]) return 0;
    return 1;
}
void app_term_selftest(void) {
    struct app *a = &g_termtest;
    g_tt_pass = g_tt_fail = 0;
    kprintf("[termtest] driving grid_write on a %dx%d scratch grid\n", 20, 5);

    tt_fresh();
    tt_w("TOPROW\n");
    tt_w("\x1b[5;1H");
    tt_w("12345678901234567890");
    tt_ck("20 chars on the last row does not scroll", tt_row_is(0, "TOPROW"));
    tt_ck("cursor parks in the last column", a->cx == 19 && a->cy == 4 && a->wrap_pend);
    tt_w("A");
    tt_ck("the next character wraps and scrolls", a->cy == 4 && a->cx == 1 && tt_row_is(4, "A"));

    tt_fresh();
    tt_w("\x1b[41mR\x1b[0mP");
    tt_ck("SGR 41 sets a cell background", a->gbg[0][0] != 0 && a->gbg[0][1] == 0);
    tt_fresh();
    tt_w("\x1b[48;5;21mB");
    tt_ck("SGR 48;5;N sets a cell background", a->gbg[0][0] != 0);
    tt_fresh();
    tt_w("\x1b[48;2;200;30;30mT");
    tt_ck("SGR 48;2;R;G;B sets a cell background", a->gbg[0][0] != 0);

    tt_fresh();
    tt_w("\x1b[32mN\x1b[7mI\x1b[27mN");
    tt_ck("SGR 7 inverts, SGR 27 restores",
          a->gbg[0][0] == 0 && a->gbg[0][1] != 0 && a->gbg[0][2] == 0);

    tt_fresh();
    tt_w("\x1b[31mr");
    { uint8_t plain = a->gcol[0][0];
      tt_fresh();
      tt_w("\x1b[31m\x1b[1mb");
      tt_ck("ESC[1m after a colour brightens it", a->gcol[0][0] != plain); }

    tt_fresh();
    tt_w("\x1b[38;2;255;255;255;48;2;0;0;0mZ");
    tt_ck("a 27-byte SGR leaves no literal text", tt_row_is(0, "Z") && a->cx == 1);

    tt_fresh();
    tt_w("\x1b[?25l");
    tt_ck("ESC[?25l hides the caret", a->caret_off == 1);
    tt_w("\x1b[?25h");
    tt_ck("ESC[?25h shows it again", a->caret_off == 0);

    tt_fresh();
    tt_w("PRIMARY\n");
    tt_w("\x1b[?1049h");
    tt_ck("entering the alternate screen blanks it", tt_row_is(0, "       ") && a->alt_on);
    tt_w("ALT");
    tt_w("\x1b[?1049l");
    tt_ck("leaving it restores the primary screen", tt_row_is(0, "PRIMARY") && !a->alt_on);
    tt_ck("...and the cursor with it", a->cy == 1 && a->cx == 0);

    tt_fresh();
    tt_w("\x1b[3;5H\x1b[s\x1b[1;1H\x1b[u");
    tt_ck("ESC[s / ESC[u round-trip the cursor", a->cy == 2 && a->cx == 4);
    tt_w("\x1b[2;2H\x1b""7\x1b[5;5H\x1b""8");
    tt_ck("ESC 7 / ESC 8 round-trip the cursor", a->cy == 1 && a->cx == 1);

    tt_fresh();
    tt_w("\x1b[4;3H\x1b[6n");
    { char got[16]; int n = 0;
      while (n < 15) { int c = iq_get(a); if (c < 0) break; got[n++] = (char)c; }
      got[n] = 0;
      int ok = (n == 6 && got[0] == 0x1B && got[1] == '[' && got[2] == '4' &&
                got[3] == ';' && got[4] == '3' && got[5] == 'R');
      tt_ck("ESC[6n is answered with the cursor position", ok); }

    tt_fresh();
    tt_w("R0\nR1\nR2\nR3\nR4");
    tt_w("\x1b[2;4r");
    tt_w("\x1b[4;1H\n");
    tt_ck("a scroll inside a region leaves row 0 alone", tt_row_is(0, "R0"));
    tt_ck("...scrolls only the region", tt_row_is(1, "R2") && tt_row_is(2, "R3"));
    tt_ck("...and leaves the rows below it alone", tt_row_is(4, "R4"));

    tt_fresh();
    tt_w("ab\tc");
    tt_ck("TAB advances to the next 8-column stop", a->cx == 9 && tt_row_is(0, "ab      c"));
    tt_fresh();
    tt_w("x\x07y");
    tt_ck("BEL prints nothing", tt_row_is(0, "xy") && a->cx == 2);

    tt_fresh();
    tt_w("ABCDE\x1b[1;3H\x1b[1J");
    tt_ck("ESC[1J erases backward, not forward", tt_row_is(0, "   DE"));

    tt_fresh();
    tt_w("ABCDE\x1b[1;2H\x1b[P");
    tt_ck("ESC[P deletes a character and shifts left", tt_row_is(0, "ACDE"));
    tt_fresh();
    tt_w("ABCDE\x1b[1;2H\x1b[2@");
    tt_ck("ESC[@ inserts blanks and shifts right", tt_row_is(0, "A  BCD"));
    tt_fresh();
    tt_w("R0\nR1\nR2");
    tt_w("\x1b[2;1H\x1b[L");
    tt_ck("ESC[L inserts a line", tt_row_is(0, "R0") && tt_row_is(1, "  ") && tt_row_is(2, "R1"));
    tt_fresh();
    tt_w("R0\nR1\nR2");
    tt_w("\x1b[1;1H\x1b[M");
    tt_ck("ESC[M deletes a line", tt_row_is(0, "R1") && tt_row_is(1, "R2"));

    tt_fresh();
    tt_w("\x1b(B" "ok");
    tt_ck("ESC ( B prints no literal B", tt_row_is(0, "ok"));
    tt_fresh();
    tt_w("\x1bPtmux;something\x1b\\" "ok");
    tt_ck("a DCS string prints nothing", tt_row_is(0, "ok"));
    tt_fresh();
    tt_w("\x1b_apc payload\x1b\\" "ok");
    tt_ck("an APC string prints nothing", tt_row_is(0, "ok"));

    tt_fresh();
    tt_w("\x1b[31mRED\x1b[0m\n\n\n\n\n\n");
    tt_ck("a scrolled-off line enters the scrollback", a->sb_count >= 1 && a->sb[0][0] == 'R');
    tt_ck("...with its colour", a->sbcol[0][0] != 0);
    tt_w("\x1b[3J");
    tt_ck("ESC[3J clears the scrollback", a->sb_count == 0);

    tt_fresh();
    tt_w("\x1b[3;3H\x1b[>4;2m" "X");
    tt_ck("ESC[>4;2m is not executed as an SGR", a->cy == 2 && tt_row_is(2, "  X"));

    kprintf("[termtest] %d ok, %d FAILED\n", g_tt_pass, g_tt_fail);
    if (!g_tt_fail) kprintf("[termtest] TERMSELFTEST PASSED (%d checks)\n", g_tt_pass);
    else            kprintf("[termtest] TERMSELFTEST FAILED\n");
}

static unsigned hist_recall(struct app *a, char *buf, unsigned max, unsigned cur_n,
                            int idx, int cx0, int cy0) {
    grid_erase(a, (int)cur_n, cx0, cy0);
    unsigned n = 0;
    if (idx >= 0 && idx < a->hist_n) {
        const char *h = a->hist[idx];
        while (h[n] && n < max - 1) { grid_putc(a, h[n]); buf[n] = h[n]; n++; }
    }
    return n;
}

static struct termios g_termios = { ICANON | ECHO | ISIG, { [VINTR] = 3, [VEOF] = 4, [VERASE] = 0x7f, [VKILL] = 0x15 } };
int app_tcgetattr(struct termios *t) { if (!t) return -1; *t = g_termios; return 0; }
int app_tcsetattr(const struct termios *t) { if (!t) return -1; g_termios = *t; return 0; }
int app_tcflush(int queue_selector) {
    struct app *a = cur();
    if (!a) return -1;
    if (queue_selector != TCIFLUSH && queue_selector != TCOFLUSH && queue_selector != TCIOFLUSH) return -1;
    if (queue_selector == TCIFLUSH || queue_selector == TCIOFLUSH) a->it = a->ih;
    return 0;
}
int app_tcdrain(void) { return cur() ? 0 : -1; }

static int tty_raw_read(struct app *a, char *buf, unsigned max) {
    unsigned n = 0;
    while (n < max) {
        uint64_t f = irq_save();
        if (a->kill) { irq_restore(f); a->exited = 1; app_stop_siblings(a); task_exit(); }
        int c = iq_get(a);
        if (c < 0) {
            irq_restore(f);
            if (n > 0) break;
            task_block(); continue;
        }
        irq_restore(f);
        if (c >= 0x81 && c <= 0x9A) c -= 0x80;
        else if (c >= 0x80) continue;
        buf[n++] = (char)c;
        if (g_termios.c_lflag & ECHO) { char e = (char)c; app_sys_write(&e, 1); }
    }
    return (int)n;
}

int app_sys_read(char *buf, unsigned max) {
    struct app *a = cur();
    if (!(g_termios.c_lflag & ICANON)) return tty_raw_read(a, buf, max);
    unsigned n = 0;
    unsigned cur_i = 0;
    int cx0 = a->cx, cy0 = a->cy;
    a->hist_pos = a->hist_n;
    while (n < max) {
        uint64_t f = irq_save();
        if (a->kill) { irq_restore(f); a->exited = 1; app_stop_siblings(a); task_exit(); }
        int c = iq_get(a);
        if (c < 0) { irq_restore(f); task_block(); continue; }
        irq_restore(f);
        switch (c) {
            case 0x81: c = 0x01; break;
            case 0x85: c = 0x05; break;
            case 0x82: c = 0x13; break;
            case 0x86: c = 0x14; break;
            case 0x90: c = 0x11; break;
            case 0x8e: c = 0x12; break;
            case 0x84: c = 0x04; break;
            case 0x88: c = 0x08; break;
        }
        if (c == 0x83) {
            cursor_fwd(a, (int)(n - cur_i));
            grid_putc(a, '^'); grid_putc(a, 'C'); grid_putc(a, '\n');
            buf[0] = 0; return 0;
        }
        if (c == 0x8b || c == 0x95 || c == 0x97) {
            unsigned oldlen = n, oldcur = cur_i;
            if (c == 0x8b) { n = cur_i; }
            else if (c == 0x95) {
                for (unsigned k = cur_i; k < n; k++) buf[k - cur_i] = buf[k];
                n -= cur_i; cur_i = 0;
            } else {
                unsigned ws = cur_i;
                while (ws > 0 && buf[ws-1] == ' ') ws--;
                while (ws > 0 && buf[ws-1] != ' ') ws--;
                unsigned del = cur_i - ws;
                for (unsigned k = cur_i; k < n; k++) buf[k - del] = buf[k];
                n -= del; cur_i = ws;
            }
            cursor_back(a, (int)oldcur);
            emit_range(a, buf, 0, n);
            for (unsigned k = n; k < oldlen; k++) grid_putc(a, ' ');
            cursor_back(a, (int)((oldlen > n ? oldlen : n) - cur_i));
            continue;
        }
        if (c == 0x8c) {
            int oy = cy0, span = a->cy - cy0; if (span < 0) span = 0;
            for (int r = 0; r <= span && oy + r < a->rows; r++)
                for (int col = 0; col < a->cols; col++) {
                    a->grid[r][col] = a->grid[oy + r][col];
                    a->gcol[r][col] = a->gcol[oy + r][col];
                }
            for (int r = span + 1; r < a->rows; r++)
                for (int col = 0; col < a->cols; col++) { a->grid[r][col] = ' '; a->gcol[r][col] = 0; }
            a->cy -= oy; cy0 = 0; a->view = 0; a->gdirty = 1;
            continue;
        }
        if (c >= 0x80) continue;
        if (c == '\n' || c == '\r') {
            cursor_fwd(a, (int)(n - cur_i)); cur_i = n;
            if (n > 0) {
                int len = n < 95 ? (int)n : 95, slot;
                if (a->hist_n < HIST_N) slot = a->hist_n++;
                else { for (int k = 1; k < HIST_N; k++) memcpy(a->hist[k-1], a->hist[k], 96); slot = HIST_N - 1; }
                for (int i = 0; i < len; i++) a->hist[slot][i] = buf[i];
                a->hist[slot][len] = 0;
            }
            grid_putc(a, '\n'); buf[n++] = '\n'; break;
        }
        if (c == '\b' || c == 127) {
            if (cur_i > 0) {
                for (unsigned i = cur_i; i < n; i++) buf[i-1] = buf[i];
                n--; cur_i--;
                cursor_back(a, 1);
                emit_range(a, buf, cur_i, n); grid_putc(a, ' ');
                cursor_back(a, (int)(n - cur_i) + 1);
            }
            continue;
        }
        if (c == 0x04) {
            if (cur_i < n) {
                for (unsigned i = cur_i + 1; i < n; i++) buf[i-1] = buf[i];
                n--;
                emit_range(a, buf, cur_i, n); grid_putc(a, ' ');
                cursor_back(a, (int)(n - cur_i) + 1);
            }
            continue;
        }
        if (c == 0x13) { if (cur_i > 0) { cursor_back(a, 1); cur_i--; } continue; }
        if (c == 0x14) { if (cur_i < n) { cursor_fwd(a, 1); cur_i++; } continue; }
        if (c == 0x01) { if (cur_i > 0) { cursor_back(a, (int)cur_i); cur_i = 0; } continue; }
        if (c == 0x05) { if (cur_i < n) { cursor_fwd(a, (int)(n - cur_i)); cur_i = n; } continue; }
        if (c == 0x11) {
            if (a->hist_pos > 0) {
                cursor_fwd(a, (int)(n - cur_i));
                n = hist_recall(a, buf, max, n, --a->hist_pos, cx0, cy0); cur_i = n;
            }
            continue;
        }
        if (c == 0x12) {
            if (a->hist_pos < a->hist_n) {
                cursor_fwd(a, (int)(n - cur_i));
                n = hist_recall(a, buf, max, n, ++a->hist_pos, cx0, cy0); cur_i = n;
            }
            continue;
        }
        if (c == '\t') {
            cursor_fwd(a, (int)(n - cur_i)); cur_i = n;
            int ws = (int)n; while (ws > 0 && buf[ws-1] != ' ') ws--;
            int plen = (int)n - ws, slash = 0;
            for (int i = ws; i < (int)n; i++) if (buf[i] == '/') slash = 1;
            if ((plen > 0 || ws > 0) && !slash) {
                vfs_dirent *e = kmalloc(32 * sizeof *e);
                int ne = e ? vfs_list(e, 32) : 0;
                const char *names[32];
                for (int i = 0; i < ne; i++) names[i] = e[i].name;
                int nm, fmi, cpl = complete_scan(names, ne, buf + ws, plen, &nm, &fmi);
                if (nm >= 1 && cpl > plen) {
                    grid_erase(a, plen, cx0, cy0); n -= (unsigned)plen;
                    for (int k = 0; k < cpl && n + 1 < max; k++) {
                        grid_putc(a, e[fmi].name[k]); buf[n++] = e[fmi].name[k];
                    }
                    if (nm == 1 && n + 1 < max) {
                        char tail = e[fmi].name[cpl] == '/' ? '/' : ' ';
                        grid_putc(a, tail); buf[n++] = tail;
                    }
                } else if (nm > 1) {
                    char psave[APP_COLS_MAX]; uint8_t csave[APP_COLS_MAX];
                    int pn = cx0 < a->cols ? cx0 : a->cols;
                    for (int k = 0; k < pn; k++) { psave[k] = a->grid[cy0][k]; csave[k] = a->gcol[cy0][k]; }
                    grid_putc(a, '\n');
                    for (int i = 0; i < ne; i++) {
                        if (!complete_match(e[i].name, buf + ws, plen)) continue;
                        for (int k = 0; e[i].name[k]; k++) grid_putc(a, e[i].name[k]);
                        grid_putc(a, ' '); grid_putc(a, ' ');
                    }
                    grid_putc(a, '\n');
                    uint8_t savecol = a->curcol;
                    for (int k = 0; k < pn; k++) { a->curcol = csave[k]; grid_putc(a, psave[k]); }
                    a->curcol = savecol;
                    cx0 = a->cx; cy0 = a->cy;
                    emit_range(a, buf, 0, n);
                }
                if (e) kfree(e);
            }
            cur_i = n;
            continue;
        }
        if (c < 32) continue;
        if (n + 1 < max) {
            for (unsigned i = n; i > cur_i; i--) buf[i] = buf[i-1];
            buf[cur_i] = (char)c; n++;
            emit_range(a, buf, cur_i, n); cur_i++;
            cursor_back(a, (int)(n - cur_i));
        }
    }
    return (int)n;
}

uint64_t app_heap_base(void) { return UHEAP_BASE; }
static int app_tlb_sync(struct app *a);
void app_set_break(uint64_t addr) {
    struct app *a = cur();
    if (!a) return;
    if (!a->heap_end) a->heap_end = UHEAP_BASE;
    if (addr < UHEAP_BASE) addr = UHEAP_BASE;
    addr = (addr + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (addr >= a->heap_end) return;
    uint64_t top = (a->heap_end + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    a->heap_end = addr;
    uint64_t fr[64]; int n = 0, leaked = 0;
    for (uint64_t v = addr; v < top; v += PAGE_SIZE) {
        uint64_t ph = vmm_translate(v);
        if (!ph) continue;
        vmm_unmap(v);
        fr[n++] = ph & ~(uint64_t)(PAGE_SIZE - 1);
        if (n == 64 || v + PAGE_SIZE >= top) {
            if (app_tlb_sync(a)) { for (int k = 0; k < n; k++) pmm_free_frame(fr[k]); }
            else leaked += n;
            n = 0;
        }
    }
    if (n) { if (app_tlb_sync(a)) { for (int k = 0; k < n; k++) pmm_free_frame(fr[k]); } else leaked += n; }
    if (leaked) kprintf("[app] brk shrink leaked %d frame(s): the shootdown did not complete\n", leaked);
}

uint64_t app_sbrk(long inc) {
    struct app *a = cur();
    if (!a) return (uint64_t)-1;
    if (!a->heap_end) a->heap_end = UHEAP_BASE;
    uint64_t old = a->heap_end;
    if (inc <= 0) return old;
    uint64_t pages  = ((uint64_t)inc + PAGE_SIZE - 1) / PAGE_SIZE;
    uint64_t newend = old + pages * PAGE_SIZE;
    if (newend > UHEAP_LIMIT || newend < old) return (uint64_t)-1;
    if (a->rlim_data && (newend - UHEAP_BASE) > a->rlim_data) return (uint64_t)-1;
    for (uint64_t v = old; v < newend; v += PAGE_SIZE) {
        uint64_t frame = pmm_alloc_frame();
        if (!frame) {
            for (uint64_t u = old; u < v; u += PAGE_SIZE) {
                uint64_t ph = vmm_translate(u);
                vmm_unmap(u);
                if (ph) pmm_free_frame(ph);
            }
            kprintf("[app] '%s' out of memory: sbrk(%ld) failed, no free frames (increase QEMU -m?)\n",
                    a->title ? a->title : "?", inc);
            app_oom_kill();
            return (uint64_t)-1;
        }
        { uint8_t *z = (uint8_t *)hhdm(frame); memset(z, 0, PAGE_SIZE); }
        vmm_map(v, frame, PTE_WRITABLE | PTE_USER | PTE_NX);
    }
    a->heap_end = newend;
    return old;
}

static int app_vma_carve(struct app *a, uint64_t addr, uint64_t len);
static int app_vma_carve_ex(struct app *a, uint64_t addr, uint64_t len, int except);

#define MMAP_BASE  0x100000000ull
#define MMAP_TOP   0x200000000000ull

#define VMA_NPATH 1024
static char g_vma_paths[VMA_NPATH][256];
static int  g_vma_npath;

static short vma_intern_path(const char *p) {
    if (!p || !p[0]) return -1;
    for (int i = 0; i < g_vma_npath; i++) {
        int k = 0;
        while (g_vma_paths[i][k] && g_vma_paths[i][k] == p[k]) k++;
        if (!g_vma_paths[i][k] && !p[k]) return (short)i;
    }
    if (g_vma_npath >= VMA_NPATH) {
        kprintf("[app] VMA path table FULL (%d) -- refusing to map %s\n", VMA_NPATH, p);
        return -1;
    }
    int k = 0; for (; p[k] && k < 255; k++) g_vma_paths[g_vma_npath][k] = p[k];
    g_vma_paths[g_vma_npath][k] = 0;
    if (p[k]) return -1;
    return (short)g_vma_npath++;
}
static const char *vma_path(struct app *a, int vi) {
    short f = a->vma[vi].fidx;
    return (f >= 0 && f < g_vma_npath) ? g_vma_paths[f] : "";
}

static uint64_t vma_find_gap(struct app *a, uint64_t len, uint64_t align);

#define vma_reserve(a, len, align, out) vma_reserve_line((a), (len), (align), (out), __LINE__)
static int vma_reserve_line(struct app *a, uint64_t len, uint64_t align, uint64_t *out, unsigned line) {
    uint64_t f = vma_alloc_lock(a);
    uint64_t addr = vma_find_gap(a, len, align);
    int slot = -1;
    if (addr) {
        slot = vma_pick_slot(a);
        if (slot >= 0) {
            for (unsigned b = 0; b < sizeof a->vma[0]; b++) ((char *)&a->vma[slot])[b] = 0;
            a->vma[slot].oline = (unsigned short)line;
            a->vma[slot].fidx = -1; a->vma[slot].mfd = -1;
            a->vma[slot].prot = VMA_PROT_READ | VMA_PROT_WRITE;
            a->vma[slot].start = addr;
            a->vma[slot].len   = len;
            if (slot >= a->nvma) a->nvma = slot + 1;
        }
    }
    vma_alloc_unlock(a, f);
    if (slot >= 0) vma_published(a, slot);
    if (slot >= 0 && out) *out = addr;
    return slot;
}

static void vma_release(struct app *a, int slot) {
    uint64_t f = vma_alloc_lock(a);
    a->vma[slot].start = 0;
    a->vma[slot].fidx = -1; a->vma[slot].mfd = -1;
    a->vma[slot].file_backed = 0; a->vma[slot].shared = 0;
    a->vma[slot].huge = 0; a->vma[slot].sealed = 0; a->vma[slot].uffd = 0;
    a->vma[slot].locked = 0; a->vma[slot].prot = 0;
    a->vma[slot].len = 0;
    vma_alloc_unlock(a, f);
}

#define vma_reserve_at(a, addr, len, refuse) vma_reserve_at_line((a), (addr), (len), (refuse), __LINE__)
static int vma_reserve_at_line(struct app *a, uint64_t addr, uint64_t len, int refuse_overlap,
                               unsigned line) {
    uint64_t f = vma_alloc_lock(a);
    int slot = -1;
    int clash = 0;
    if (refuse_overlap)
        for (int i = 0; i < a->nvma; i++) {
            if (!a->vma[i].len) continue;
            uint64_t s = a->vma[i].start, e = s + a->vma[i].len;
            if (addr < e && s < addr + len) { clash = 1; break; }
        }
    if (!clash) slot = vma_pick_slot(a);
    if (slot >= 0) {
        for (unsigned b = 0; b < sizeof a->vma[0]; b++) ((char *)&a->vma[slot])[b] = 0;
        a->vma[slot].oline = (unsigned short)line;
        a->vma[slot].fidx = -1; a->vma[slot].mfd = -1;
        a->vma[slot].prot = VMA_PROT_READ | VMA_PROT_WRITE;
        a->vma[slot].start = addr;
        a->vma[slot].len   = len;
        if (slot >= a->nvma) a->nvma = slot + 1;
    }
    vma_alloc_unlock(a, f);
    if (slot >= 0) vma_published(a, slot);
    return slot;
}

static unsigned long g_gap_collisions;
static unsigned long g_gap_fails;
static void gap_report_neighbours(struct app *a, uint64_t p) {
    uint64_t below_end = 0, above_start = ~0ull;
    int bi = -1, ai = -1;
    for (int i = 0; i < a->nvma; i++) {
        if (!a->vma[i].len) continue;
        uint64_t s0 = a->vma[i].start, e0 = s0 + a->vma[i].len;
        if (e0 <= p && e0 > below_end) { below_end = e0; bi = i; }
        if (s0 > p && s0 < above_start) { above_start = s0; ai = i; }
    }
    kprintf("[vma]    nearest VMA below ends at %lx (vma[%d], %lu page(s) below this one); "
            "nearest above starts at %lx (vma[%d])\n",
            (unsigned long)below_end, bi,
            below_end ? (unsigned long)((p - below_end) / PAGE_SIZE) : 0,
            (unsigned long)(above_start == ~0ull ? 0 : above_start), ai);
    if (p >= ELF_DYN_BASE && p < ELF_DYN_BASE + (256u << 20))
        kprintf("[vma]    it is inside the ELF LOAD window (%lx+256M): a mapping elf_load made "
                "that no VMA was ever created for -- a bounded class, not a race\n",
                (unsigned long)ELF_DYN_BASE);
    else if (p >= MMAP_BASE)
        kprintf("[vma]    it is in open mmap space (>= %lx), so it is a mapping whose VMA was "
                "DROPPED while its pages stayed mapped -- a race, not a missing registration\n",
                (unsigned long)MMAP_BASE);
    else
        kprintf("[vma]    it is below the mmap region, so it belongs to the image or the "
                "initial stack\n");
}

static int gap_is_clear(uint64_t addr, uint64_t len) {
    uint64_t end = addr + len;
    for (uint64_t p = addr; p < end; p += HUGE_SIZE) {
        if (vmm_pte_raw(p) & PTE_PRESENT) {
            g_gap_collisions++;
            if (g_gap_collisions <= 8) {
                kprintf("[vma] ** the gap chosen at %lx+%lx is NOT EMPTY: %lx is already mapped "
                        "(pte %lx) with no VMA covering it. Two allocations would have shared "
                        "pages. Refusing this range. **\n",
                        (unsigned long)addr, (unsigned long)len, (unsigned long)p,
                        (unsigned long)vmm_pte_raw(p));
                struct app *ca = cur(); if (ca) gap_report_neighbours(ca, p);
            }
            return 0;
        }
    }
    if (len > PAGE_SIZE && (vmm_pte_raw(end - PAGE_SIZE) & PTE_PRESENT)) {
        g_gap_collisions++;
        if (g_gap_collisions <= 8)
            kprintf("[vma] ** the gap chosen at %lx+%lx is NOT EMPTY at its last page %lx **\n",
                    (unsigned long)addr, (unsigned long)len, (unsigned long)(end - PAGE_SIZE));
        return 0;
    }
    return 1;
}

static uint64_t vma_find_gap(struct app *a, uint64_t len, uint64_t align) {
    if (!len) return 0;
    for (int pass = 0; pass < 2; pass++) {
        uint64_t cand = pass == 0 ? (a->aslr_mmap_base ? a->aslr_mmap_base : MMAP_BASE) : MMAP_BASE;
        if (cand < MMAP_BASE) cand = MMAP_BASE;
        if (align) cand = (cand + align - 1) & ~(align - 1);
        for (;;) {
            uint64_t end = cand + len;
            if (end > MMAP_TOP || end < cand) break;
            int clash = 0;
            for (int i = 0; i < a->nvma; i++) {
                uint64_t s0 = a->vma[i].start, e0 = s0 + a->vma[i].len;
                if (cand < e0 && s0 < end) {
                    cand = e0 + PAGE_SIZE;
                    if (align) cand = (cand + align - 1) & ~(align - 1);
                    clash = 1;
                    break;
                }
            }
            if (!clash) {
                if (gap_is_clear(cand, len)) return cand;
                cand += HUGE_SIZE;
                if (align) cand = (cand + align - 1) & ~(align - 1);
                continue;
            }
        }
    }
    g_gap_fails++;
    if (g_gap_fails <= 8)
        kprintf("[vma] ** NO GAP for len %lx align %lx: the address space search failed with %d "
                "VMAs mapped. mmap will return ENOMEM, and a caller that does not check gets "
                "NULL. **\n",
                (unsigned long)len, (unsigned long)align, a->nvma);
    return 0;
}

static uint64_t aslr_mmap_pick(void) {
    uint16_t r = 0; random_bytes(&r, sizeof r);
    return MMAP_BASE + ((uint64_t)(r & 0x3FFF) * PAGE_SIZE);
}
uint64_t app_aslr_base(int pid) {
    struct app *t = pid ? app_by_pid(pid) : cur();
    return t ? t->aslr_mmap_base : 0;
}

static uint64_t app_mmap_fixed_nl(uint64_t addr, uint64_t len) {
    struct app *a = cur();
    if (!a || len == 0) return 0;
    if (addr & (PAGE_SIZE - 1)) return 0;
    len = (len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (vma_full(a)) return 0;
    if (a->rlim_as && app_vma_total(a) + len > a->rlim_as) return 0;
    if (addr < MMAP_BASE || addr + len > MMAP_TOP || addr + len < addr) return 0;
    int vs0 = vma_reserve_at(a, addr, len, 0);
    if (vs0 < 0) return 0;
    if (app_vma_carve_ex(a, addr, len, vs0) != 0) {
        vma_release(a, vs0);
        return 0;
    }
    a->vma[vs0].sealed = 0;
    a->vma[vs0].uffd  = 0;
    a->vma[vs0].file_backed = 0;
    a->vma[vs0].locked = a->mlock_future;
    a->vma[vs0].huge = 0;
    a->vma[vs0].shared = 0;
    a->vma[vs0].foff = 0;
    a->vma[vs0].fidx = -1;

    if (addr + len + PAGE_SIZE > a->mmap_next) a->mmap_next = addr + len + PAGE_SIZE;
    return addr;
}
static uint64_t app_mmap_hint_nl(uint64_t addr, uint64_t len) {
    struct app *a = cur();
    if (!a || len == 0) return 0;
    if (addr & (PAGE_SIZE - 1)) return 0;
    len = (len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (vma_full(a)) return 0;
    if (a->rlim_as && app_vma_total(a) + len > a->rlim_as) return 0;
    if (addr < MMAP_BASE || addr + len > MMAP_TOP || addr + len < addr) return 0;
    int vs0 = vma_reserve_at(a, addr, len, 1);
    if (vs0 < 0) return 0;
    a->vma[vs0].locked = a->mlock_future;
    if (addr + len + PAGE_SIZE > a->mmap_next) a->mmap_next = addr + len + PAGE_SIZE;
    return addr;
}
uint64_t app_mmap_hint(uint64_t addr, uint64_t len) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    uint64_t r_ = app_mmap_hint_nl(addr, len);
    vma_unlock(a_, f_);
    return r_;
}

uint64_t app_mmap_fixed(uint64_t addr, uint64_t len) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    uint64_t r_ = app_mmap_fixed_nl(addr, len);
    vma_unlock(a_, f_);
    return r_;
}

static uint64_t app_mmap_nl(uint64_t len) {
    struct app *a = cur();
    if (!a || len == 0) return 0;
    if (vma_full(a))
        kprintf("[app] '%s': OUT OF VMA SLOTS (%d) -- mmap refused with the window still free\n",
                a->title ? a->title : "?", APP_MAXVMA);
    len = (len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (vma_full(a)) return 0;
    if (a->rlim_as && app_vma_total(a) + len > a->rlim_as) return 0;
    uint64_t addr = 0;
    int vs1 = vma_reserve(a, len, len >= HUGE_SIZE ? HUGE_SIZE : 0, &addr);
    if (vs1 < 0) return 0;
    if (addr + len > MMAP_TOP || addr + len < addr) { vma_release(a, vs1); return 0; }
    a->vma[vs1].locked = a->mlock_future;

    a->mmap_next = addr + len + PAGE_SIZE;
    vma_audit(a, "mmap");
    return addr;
}
uint64_t app_mmap(uint64_t len) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    uint64_t r_ = app_mmap_nl(len);
    vma_unlock(a_, f_);
    return r_;
}

static uint64_t app_mmap_huge_nl(uint64_t len) {
    struct app *a = cur();
    if (!a || len == 0) return 0;
    len = (len + HUGE_SIZE - 1) & ~(HUGE_SIZE - 1);
    if (vma_full(a)) return 0;
    if (a->rlim_as && app_vma_total(a) + len > a->rlim_as) return 0;
    uint64_t addr = 0;
    int vs2 = vma_reserve(a, len, HUGE_SIZE, &addr);
    if (vs2 < 0) return 0;
    if (addr + len > MMAP_TOP || addr + len < addr) { vma_release(a, vs2); return 0; }
    a->vma[vs2].huge = 1;

    a->mmap_next = addr + len + HUGE_SIZE;
    return addr;
}
uint64_t app_mmap_huge(uint64_t len) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    uint64_t r_ = app_mmap_huge_nl(len);
    vma_unlock(a_, f_);
    return r_;
}

uint64_t app_mmap_file_at(const char *path, uint64_t addr, uint64_t len,
                          uint64_t off, int shared) {
    struct app *a = cur();
    if (!a || len == 0 || !path) return 0;
    if ((addr | off) & (PAGE_SIZE - 1)) return 0;
    len = (len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (vma_full(a)) return 0;
    if (a->rlim_as && app_vma_total(a) + len > a->rlim_as) return 0;
    int vs3;
    if (!addr) {
        vs3 = vma_reserve(a, len, 0, &addr);
        if (vs3 < 0) return 0;
        if (addr < MMAP_BASE || addr + len > MMAP_TOP || addr + len < addr) {
            vma_release(a, vs3); return 0;
        }
    } else {
        if (addr < MMAP_BASE || addr + len > MMAP_TOP || addr + len < addr) return 0;
        vs3 = vma_reserve_at(a, addr, len, 0);
        if (vs3 < 0) return 0;
        if (app_vma_carve_ex(a, addr, len, vs3) != 0) { vma_release(a, vs3); return 0; }
    }
    a->vma[vs3].sealed = 0;
    a->vma[vs3].uffd  = 0;
    a->vma[vs3].file_backed = 1;
    a->vma[vs3].locked = 0;
    a->vma[vs3].huge = 0;
    a->vma[vs3].shared = shared ? 1 : 0;
    a->vma[vs3].foff = off;
    a->vma[vs3].fidx = vma_intern_path(path);
    if (a->vma[vs3].fidx < 0) { vma_release(a, vs3); return 0; }

    if (addr + len + PAGE_SIZE > a->mmap_next) a->mmap_next = addr + len + PAGE_SIZE;
    return addr;
}

uint64_t app_mmap_file(const char *path, uint64_t len, int shared) {
    struct app *a = cur();
    if (!a || len == 0 || !path) return 0;
    len = (len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (vma_full(a)) return 0;
    if (a->rlim_as && app_vma_total(a) + len > a->rlim_as) return 0;
    uint64_t addr = 0;
    int vs4 = vma_reserve(a, len, 0, &addr);
    if (vs4 < 0) return 0;
    if (addr + len > MMAP_TOP || addr + len < addr) { vma_release(a, vs4); return 0; }
    a->vma[vs4].file_backed = 1;
    a->vma[vs4].shared = shared ? 1 : 0;
    a->vma[vs4].foff = 0;
    a->vma[vs4].fidx = vma_intern_path(path);
    if (a->vma[vs4].fidx < 0) { vma_release(a, vs4); return 0; }

    a->mmap_next = addr + len + PAGE_SIZE;
    return addr;
}

#define MSYNC_BATCH 64
static int app_msync_of(struct app *a, uint64_t addr, uint64_t len) {
    if (!a || !a->cr3) return -1;
    uint64_t end = addr + len;
    if (end < addr) end = ~(uint64_t)0;
    for (int i = 0; i < a->nvma; i++) {
        if (!a->vma[i].file_backed || !a->vma[i].shared) continue;
        uint64_t vstart = a->vma[i].start, vend = vstart + a->vma[i].len;
        uint64_t lo = addr > vstart ? addr : vstart;
        uint64_t hi = end   < vend  ? end   : vend;
        if (lo >= hi) continue;
        int any_dirty = 0;
        for (uint64_t page = lo & ~(uint64_t)(PAGE_SIZE - 1); page < hi; page += PAGE_SIZE)
            if (vmm_pte_in(a->cr3, page) & PTE_DIRTY) { any_dirty = 1; break; }
        if (!any_dirty) continue;

        uint64_t v_foff = a->vma[i].foff, v_start = a->vma[i].start;
        char vpath[VFS_PATH_MAX];
        {   const char *sp = vma_path(a, i); unsigned k = 0;
            for (; sp && sp[k] && k < sizeof(vpath) - 1; k++) vpath[k] = sp[k];
            vpath[k] = 0; }
        struct statx st;
        if (vfs_stat(vpath, &st) != 0) continue;
        uint64_t fsz = (uint64_t)st.stx_size;

        uint64_t page = lo & ~(uint64_t)(PAGE_SIZE - 1);
        while (page < hi) {
            struct { uint64_t off, phys; uint32_t n; } w[MSYNC_BATCH];
            int nw = 0;
            uint64_t mfl = vma_lock(a);
            for (; page < hi && nw < MSYNC_BATCH; page += PAGE_SIZE) {
                uint64_t pte = vmm_pte_in(a->cr3, page);
                if (!(pte & PTE_PRESENT) || !(pte & PTE_DIRTY)) continue;
                if (page < v_start) continue;
                uint64_t fileoff = v_foff + (page - v_start);
                uint64_t phys = pte & PTE_ADDR_MASK;
                if (fileoff < fsz && !pmm_refcountable(phys)) continue;
                vmm_set_pte_in(a->cr3, page, pte & ~PTE_DIRTY);
                __asm__ volatile("invlpg (%0)" : : "r"(page) : "memory");
                if (fileoff >= fsz) continue;
                pmm_addref(phys);
                uint64_t n = fsz - fileoff; if (n > PAGE_SIZE) n = PAGE_SIZE;
                w[nw].off = fileoff; w[nw].phys = phys; w[nw].n = (uint32_t)n; nw++;
            }
            vma_unlock(a, mfl);
            if (!nw) continue;
            app_tlb_sync(a);
            int unsupported = 0;
            for (int k = 0; k < nw; k++) {
                long wr = unsupported ? VFS_PWRITE_UNSUPPORTED
                                      : vfs_pwrite(vpath, hhdm(w[k].phys), w[k].n, w[k].off);
                if (wr == VFS_PWRITE_UNSUPPORTED) unsupported = 1;
            }
            if (unsupported && fsz && fsz <= (16u << 20)) {
                char *tmp = kmalloc((size_t)fsz);
                if (tmp) {
                    long got = vfs_read(vpath, tmp, fsz);
                    if (got < 0) got = 0;
                    for (uint64_t b = (uint64_t)got; b < fsz; b++) tmp[b] = 0;
                    for (int k = 0; k < nw; k++) {
                        const char *src = (const char *)hhdm(w[k].phys);
                        for (uint32_t b = 0; b < w[k].n; b++) tmp[w[k].off + b] = src[b];
                    }
                    vfs_write(vpath, tmp, fsz);
                    kfree(tmp);
                }
            }
            for (int k = 0; k < nw; k++) pmm_free_frame(w[k].phys);
        }
    }
    return 0;
}
int app_msync(uint64_t addr, uint64_t len) { return app_msync_of(cur(), addr, len); }

static int app_vma_split_at(struct app *a, uint64_t addr) {
    if (!a) return -1;
    for (int i = 0; i < a->nvma; i++) {
        uint64_t s0 = a->vma[i].start, e0 = s0 + a->vma[i].len;
        if (addr <= s0 || addr >= e0) continue;
        if (vma_full(a)) return -1;
        uint64_t sfl = vma_alloc_lock(a);
        int ss = vma_pick_slot(a);
        if (ss < 0) { vma_alloc_unlock(a, sfl); return -1; }
        a->vma[ss] = a->vma[i];
        a->vma[ss].start = addr;
        a->vma[ss].len   = e0 - addr;
        if (vma_has_offset(a->vma[ss])) a->vma[ss].foff += addr - s0;
        if (a->vma[ss].file_backed) {
            uint64_t used = addr - s0;
            a->vma[ss].fvalid = (a->vma[i].fvalid > used) ? a->vma[i].fvalid - used : 0;
            if (a->vma[i].fvalid && a->vma[ss].fvalid == 0) a->vma[ss].fvalid = 1;
        }
        if (ss >= a->nvma) a->nvma = ss + 1;
        vma_alloc_unlock(a, sfl);
        a->vma[i].len = addr - s0;
        return 0;
    }
    return 0;
}

static int app_tlb_sync(struct app *a);
int g_cow_batch;

int g_freepoison;
static void poison_if_last(uint64_t frame) {
    if (!g_freepoison || !frame) return;
    if (pmm_refcount(frame)) return;
    uint64_t *p = (uint64_t *)hhdm(frame);
    for (unsigned i = 0; i < PAGE_SIZE / sizeof *p; i++) p[i] = 0xDEADF00DDEADF00Dull;
}
static void cow_quarantine(struct app *a, uint64_t frame) {
    if (!g_cow_batch) {
        if (app_tlb_sync(a)) { poison_if_last(frame); pmm_free_frame(frame); }
        return;
    }
    uint64_t batch[64]; int n = 0;
    uint64_t fl = vma_alloc_lock(a);
    if (a->ncowq < (int)(sizeof a->cowq / sizeof a->cowq[0])) {
        a->cowq[a->ncowq++] = frame;
        frame = 0;
    }
    if (a->ncowq >= (int)(sizeof a->cowq / sizeof a->cowq[0])) {
        for (int i = 0; i < a->ncowq; i++) batch[n++] = a->cowq[i];
        a->ncowq = 0;
    }
    vma_alloc_unlock(a, fl);
    if (n) {
        if (app_tlb_sync(a)) {
            for (int i = 0; i < n; i++) { poison_if_last(batch[i]); pmm_free_frame(batch[i]); }
        } else {
            static int told;
            if (!told) { told = 1;
                kprintf("[vmm] %d COW frames LEAKED rather than freed: the shootdown did not "
                        "complete, so another core may still map them\n", n); }
        }
    }
    if (frame) {
        if (app_tlb_sync(a)) { poison_if_last(frame); pmm_free_frame(frame); }
    }
}
void app_cow_quarantine_flush(struct app *a) {
    if (!a) return;
    uint64_t batch[64]; int n = 0;
    uint64_t fl = vma_alloc_lock(a);
    for (int i = 0; i < a->ncowq; i++) batch[n++] = a->cowq[i];
    a->ncowq = 0;
    vma_alloc_unlock(a, fl);
    if (!n) return;
    if (app_tlb_sync(a)) for (int i = 0; i < n; i++) { poison_if_last(batch[i]); pmm_free_frame(batch[i]); }
}

unsigned long g_tlb_sync_fail;
static int app_tlb_sync(struct app *a) {
    if (!a) return 1;
    for (int i = 0; i < APP_MAXTHREAD; i++)
        if (a->thr[i] && a->thr[i]->state != TASK_DEAD) {
            int ok = vmm_tlb_shootdown();
            if (!ok) {
                g_tlb_sync_fail++;
                static int told;
                if (!told) { told = 1;
                    kprintf("[vmm] a TLB shootdown did not get every ack -- any caller that "
                            "frees a frame without checking is handing away a page another "
                            "core can still reach (M2107)\n"); }
            }
            return ok;
        }
    return 1;
}

static int app_vma_carve(struct app *a, uint64_t addr, uint64_t len) {
    return app_vma_carve_ex(a, addr, len, -1);
}
#define CARVE_BATCH 128
static void carve_drain(struct app *a, uint64_t *fr, int *n, uint64_t *hfr, int *nh) {
    if (!*n && !*nh) return;
    if (app_tlb_sync(a)) {
        for (int k = 0; k < *n; k++) pmm_free_frame(fr[k]);
        for (int k = 0; k < *nh; k++) pmm_free_contiguous(hfr[k], HUGE_SIZE / PAGE_SIZE);
    } else {
        static int told;
        if (!told) { told = 1;
            kprintf("[vmm] munmap LEAKED %d frame(s) + %d hugepage(s): the shootdown did not complete, "
                    "so another core may still be using them\n", *n, *nh); }
    }
    *n = 0; *nh = 0;
}

static int app_vma_carve_ex(struct app *a, uint64_t addr, uint64_t len, int except) {
    if (!a || !len) return -1;
    uint64_t end = addr + len;
    if (end < addr) return -1;

    int extra = 0;
    for (int i = 0; i < a->nvma; i++) {
        if (i == except) continue;
        uint64_t s0 = a->vma[i].start, e0 = s0 + a->vma[i].len;
        if (end <= s0 || e0 <= addr) continue;
        if (a->vma[i].len >= (256ull << 20))
            kprintf("[vma] carve %lx-%lx cuts into vma[%d] %lx-%lx (%lu MiB)\n",
                    addr, end, i, s0, e0, (unsigned long)(a->vma[i].len >> 20));
        if (a->vma[i].sealed) return -1;
        uint64_t cs = addr > s0 ? addr : s0, ce = end < e0 ? end : e0;
        if (a->vma[i].huge && ((cs | ce) & (HUGE_SIZE - 1))) return -1;
        if (cs > s0 && ce < e0) extra++;
    }
    {
        int free_slots = APP_MAXVMA - a->nvma;
        for (int i = 0; i < a->nvma; i++) if (!a->vma[i].len) free_slots++;
        if (extra > free_slots) return -1;
    }

    for (int i = 0; i < a->nvma; ) {
        if (i == except) { i++; continue; }
        uint64_t s0 = a->vma[i].start, e0 = s0 + a->vma[i].len;
        if (end <= s0 || e0 <= addr) { i++; continue; }
        uint64_t cs = addr > s0 ? addr : s0, ce = end < e0 ? end : e0;

        if (a->vma[i].file_backed && a->vma[i].shared) app_msync(cs, ce - cs);

        {   uint64_t fr[CARVE_BATCH], hfr[8]; int nf = 0, nh = 0;
            if (a->vma[i].huge) {
                for (uint64_t p = cs; p < ce; p += HUGE_SIZE) {
                    uint64_t ph = vmm_translate(p);
                    if (!ph) continue;
                    vmm_unmap_huge(p);
                    hfr[nh++] = ph & ~(HUGE_SIZE - 1);
                    if (nh == 8) carve_drain(a, fr, &nf, hfr, &nh);
                }
            } else {
                for (uint64_t p = cs; p < ce; p += PAGE_SIZE) {
                    uint64_t ph = vmm_translate(p);
                    if (!ph) continue;
                    vmm_unmap(p);
                    fr[nf++] = ph;
                    if (nf == CARVE_BATCH) carve_drain(a, fr, &nf, hfr, &nh);
                }
            }
            carve_drain(a, fr, &nf, hfr, &nh);
        }

        if (cs == s0 && ce == e0) {
            if (a->vma[i].mfd >= 0) memfd_unref(a->vma[i].mfd);
            uint64_t tfl = vma_alloc_lock(a);
            a->vma[i].start = 0;
            a->vma[i].fidx = -1; a->vma[i].mfd = -1;
            a->vma[i].file_backed = 0; a->vma[i].shared = 0;
            a->vma[i].huge = 0; a->vma[i].sealed = 0; a->vma[i].uffd = 0;
            a->vma[i].locked = 0; a->vma[i].prot = 0;
            a->vma[i].len = 0;
            vma_alloc_unlock(a, tfl);
            i++;
            continue;
        }
        if (cs == s0) {
            uint64_t hfl = vma_alloc_lock(a);
            a->vma[i].start = ce;
            a->vma[i].len   = e0 - ce;
            vma_alloc_unlock(a, hfl);
            if (vma_has_offset(a->vma[i])) a->vma[i].foff += ce - s0;
        } else if (ce == e0) {
            uint64_t tfl2 = vma_alloc_lock(a);
            a->vma[i].len = cs - s0;
            vma_alloc_unlock(a, tfl2);
        } else {
            uint64_t cfl = vma_alloc_lock(a);
            int ns = vma_pick_slot(a);
            if (ns < 0) { vma_alloc_unlock(a, cfl); return -1; }
            a->vma[ns] = a->vma[i];
            if (a->vma[i].mfd >= 0) memfd_ref(a->vma[i].mfd);
            a->vma[ns].start = ce;
            a->vma[ns].len   = e0 - ce;
            if (vma_has_offset(a->vma[ns])) a->vma[ns].foff += ce - s0;
            if (ns >= a->nvma) a->nvma = ns + 1;
            vma_alloc_unlock(a, cfl);
            a->vma[i].len = cs - s0;
        }
        i++;
    }
    while (a->nvma > 0 && a->vma[a->nvma - 1].len == 0) a->nvma--;
    vma_audit(a, "carve");
    app_tlb_sync(a);
    return 0;
}

static int app_munmap_nl(uint64_t addr, uint64_t len) {
    struct app *a = cur();
    if (!a) return -1;
    if (addr & (PAGE_SIZE - 1)) return -1;
    len = (len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (!len) return -1;
    return app_vma_carve(a, addr, len);
}
int app_munmap(uint64_t addr, uint64_t len) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    int r_ = app_munmap_nl(addr, len);
    vma_unlock(a_, f_);
    return r_;
}

#define MREMAP_MAYMOVE 1
static uint64_t app_mremap_nl(uint64_t old_addr, uint64_t old_len, uint64_t new_len, int flags) {
    struct app *a = cur();
    if (!a || new_len == 0) return (uint64_t)-1;
    old_len = (old_len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    new_len = (new_len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    int vi = -1;
    for (int i = 0; i < a->nvma; i++) if (a->vma[i].start == old_addr) { vi = i; break; }
    if (vi < 0) return (uint64_t)-1;
    if (a->vma[vi].sealed || a->vma[vi].file_backed || a->vma[vi].huge || a->vma[vi].uffd || a->vma[vi].locked)
        return (uint64_t)-1;
    if (new_len == old_len) return old_addr;

    if (new_len < old_len) {
        uint64_t freed[64]; int nfreed = 0; int leaked = 0;
        for (uint64_t p = old_addr + new_len; p < old_addr + old_len; p += PAGE_SIZE) {
            uint64_t ph = vmm_translate(p);
            if (!ph) continue;
            vmm_unmap(p);
            if (nfreed < 64) freed[nfreed++] = ph;
            else {
                if (app_tlb_sync(a)) { for (int k = 0; k < nfreed; k++) pmm_free_frame(freed[k]); }
                else leaked += nfreed;
                nfreed = 0;
                freed[nfreed++] = ph;
            }
        }
        if (nfreed) {
            if (app_tlb_sync(a)) { for (int k = 0; k < nfreed; k++) pmm_free_frame(freed[k]); }
            else leaked += nfreed;
        }
        if (leaked) {
            static int told;
            if (!told) { told = 1;
                kprintf("[vmm] mremap LEAKED %d frame(s) rather than freeing them: the shootdown "
                        "did not complete, so another core may still be using them\n", leaked); }
        }
        a->vma[vi].len = new_len;
        return old_addr;
    }

    uint64_t old_end = old_addr + old_len, new_end = old_addr + new_len;
    if (new_end <= MMAP_TOP && new_end > old_addr) {
        if (a->rlim_as && app_vma_total(a) - old_len + new_len > a->rlim_as) return (uint64_t)-1;
        int overlap = 0;
        uint64_t gf = vma_alloc_lock(a);
        for (int i = 0; i < a->nvma; i++) if (i != vi) {
            uint64_t s = a->vma[i].start, e = s + a->vma[i].len;
            if (old_end < e && new_end > s) { overlap = 1; break; }
        }
        if (!overlap) a->vma[vi].len = new_len;
        vma_alloc_unlock(a, gf);
        if (!overlap) return old_addr;
    }
    if (!(flags & MREMAP_MAYMOVE)) return (uint64_t)-1;

    if (vma_full(a)) return (uint64_t)-1;
    if (a->rlim_as && app_vma_total(a) + new_len > a->rlim_as) return (uint64_t)-1;
    uint64_t nbase = 0;
    int vs5 = vma_reserve(a, new_len, 0, &nbase);
    if (vs5 < 0) return (uint64_t)-1;
    if (nbase + new_len > MMAP_TOP || nbase + new_len < nbase) { vma_release(a, vs5); return (uint64_t)-1; }
    uint64_t copy_len = old_len < new_len ? old_len : new_len;
    for (uint64_t off = 0; off < copy_len; off += PAGE_SIZE) {
        uint64_t ph = vmm_translate(old_addr + off);
        if (!ph) continue;
        uint64_t nf = pmm_alloc_frame();
        if (!nf) {
            for (uint64_t u = 0; u < off; u += PAGE_SIZE) { uint64_t q = vmm_translate(nbase + u); if (q) { vmm_unmap(nbase + u); pmm_free_frame(q); } }
            vma_release(a, vs5);
            return (uint64_t)-1;
        }
        uint8_t *s = (uint8_t *)hhdm(ph), *d = (uint8_t *)hhdm(nf);
        memcpy(d, s, PAGE_SIZE);
        vmm_map(nbase + off, nf, PTE_WRITABLE | PTE_USER | PTE_NX);
    }
    a->mmap_next = nbase + new_len + PAGE_SIZE;
    app_munmap_nl(old_addr, old_len);
    return nbase;
}
uint64_t app_mremap(uint64_t old_addr, uint64_t old_len, uint64_t new_len, int flags) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    uint64_t r_ = app_mremap_nl(old_addr, old_len, new_len, flags);
    vma_unlock(a_, f_);
    return r_;
}

static int app_mseal_nl(uint64_t addr, uint64_t len) {
    struct app *a = cur();
    if (!a || len == 0) return -1;
    uint64_t end = addr + len;
    if (end < addr) return -1;
    int sealed = 0;
    for (int i = 0; i < a->nvma; i++) {
        uint64_t vs = a->vma[i].start, ve = vs + a->vma[i].len;
        if (addr < ve && vs < end) { a->vma[i].sealed = 1; sealed++; }
    }
    return sealed ? sealed : -1;
}
int app_mseal(uint64_t addr, uint64_t len) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    int r_ = app_mseal_nl(addr, len);
    vma_unlock(a_, f_);
    return r_;
}

static int app_uffd_register_nl(uint64_t addr, uint64_t len) {
    struct app *a = cur();
    if (!a || len == 0) return -1;
    uint64_t end = addr + len; if (end < addr) return -1;
    int found = 0;
    for (int i = 0; i < a->nvma; i++) {
        uint64_t vs = a->vma[i].start, ve = vs + a->vma[i].len;
        if (addr < ve && vs < end) { a->vma[i].uffd = 1; found = 1; }
    }
    if (!found) return -1;
    g_uffd.active = 1; g_uffd.owner = a; g_uffd.cr3 = a->cr3;
    g_uffd.pending = 0; g_uffd.monitor = 0; g_uffd.monitor_waiting = 0; g_uffd.faulter = 0;
    return 0;
}
int app_uffd_register(uint64_t addr, uint64_t len) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    int r_ = app_uffd_register_nl(addr, len);
    vma_unlock(a_, f_);
    return r_;
}

long app_uffd_read(void) {
    uint64_t f = irq_save();
    if (!g_uffd.active) { irq_restore(f); return -1; }
    g_uffd.monitor = task_self();
    while (!g_uffd.pending) {
        g_uffd.monitor_waiting = 1;
        irq_restore(f);
        task_block();
        f = irq_save();
        g_uffd.monitor_waiting = 0;
        if (!g_uffd.active) { irq_restore(f); return -1; }
    }
    long addr = (long)g_uffd.addr;
    irq_restore(f);
    return addr;
}

int app_uffd_copy(uint64_t addr, const void *data, uint64_t len) {
    uint64_t f = irq_save();
    int ok = g_uffd.active && g_uffd.pending;
    uint64_t cr3 = g_uffd.cr3;
    irq_restore(f);
    if (!ok) return -1;
    uint64_t page = addr & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t frame = pmm_alloc_frame();
    if (!frame) return -1;
    uint8_t *d = (uint8_t *)hhdm(frame);
    const uint8_t *s = (const uint8_t *)data;
    uint64_t n = len < PAGE_SIZE ? len : PAGE_SIZE;
    for (uint64_t i = 0; i < n; i++) d[i] = s[i];
    for (uint64_t i = n; i < PAGE_SIZE; i++) d[i] = 0;
    if (vmm_map_to(cr3 & PTE_ADDR_MASK, page, frame, PTE_WRITABLE | PTE_USER | PTE_NX) < 0) {
        pmm_free_frame(frame);
        return -1;
    }
    f = irq_save();
    g_uffd.pending = 0;
    if (g_uffd.faulter) task_wake(g_uffd.faulter);
    irq_restore(f);
    return 0;
}

static int app_collapse(uint64_t addr, uint64_t len) {
    struct app *a = cur();
    if (!a || (addr & (HUGE_SIZE - 1))) return 0;
    int vi = -1;
    for (int i = 0; i < a->nvma; i++) if (a->vma[i].start == addr) { vi = i; break; }
    if (vi < 0) return 0;
    if (a->vma[vi].huge || a->vma[vi].file_backed || a->vma[vi].sealed) return 0;
    uint64_t vlen = a->vma[vi].len;
    if (vlen == 0 || (vlen & (HUGE_SIZE - 1)) || len < vlen) return 0;
    uint64_t nblk = vlen / HUGE_SIZE;
    if (nblk > 16) return 0;
    uint64_t cr3 = a->cr3;

    for (uint64_t b = 0; b < nblk; b++)
        for (int i = 0; i < 512; i++) {
            uint64_t pte = vmm_pte_in(cr3, addr + b * HUGE_SIZE + (uint64_t)i * PAGE_SIZE);
            if (!(pte & PTE_PRESENT) || (pte & PTE_HUGE)) return 0;
            if (pmm_refcount(pte & PTE_ADDR_MASK) != 0) return 0;
        }

    uint64_t newphys[16], ptphys[16];
    for (uint64_t b = 0; b < nblk; b++) {
        ptphys[b]  = vmm_pt_phys_in(cr3, addr + b * HUGE_SIZE);
        newphys[b] = ptphys[b] ? pmm_alloc_contiguous(512, 512) : 0;
        if (!ptphys[b] || !newphys[b]) {
            for (uint64_t u = 0; u < b; u++) pmm_free_contiguous(newphys[u], 512);
            if (newphys[b]) pmm_free_contiguous(newphys[b], 512);
            return 0;
        }
    }

    for (uint64_t b = 0; b < nblk; b++) {
        uint64_t base = addr + b * HUGE_SIZE;
        uint64_t *pt  = (uint64_t *)hhdm(ptphys[b]);
        for (int i = 0; i < 512; i++) {
            uint8_t *s = (uint8_t *)hhdm(pt[i] & PTE_ADDR_MASK);
            uint8_t *d = (uint8_t *)hhdm(newphys[b] + (uint64_t)i * PAGE_SIZE);
            for (int by = 0; by < PAGE_SIZE; by++) d[by] = s[by];
        }
        vmm_map_huge(base, newphys[b], PTE_WRITABLE | PTE_USER | PTE_NX);
        for (int i = 0; i < 512; i++) pmm_free_frame(pt[i] & PTE_ADDR_MASK);
        pmm_free_frame(ptphys[b]);
    }
    a->vma[vi].huge = 1;
    return (int)(nblk * 512);
}

#define MADV_DONTNEED 4
#define MADV_COLD     20
#define MADV_PAGEOUT  21
#define MADV_COLLAPSE 25
static int app_madvise_nl(uint64_t addr, uint64_t len, int advice) {
    struct app *a = cur();
    if (!a || len == 0) return -1;
    uint64_t start = addr & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t end   = (addr + len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (advice == MADV_COLD) {
        int n = 0;
        for (uint64_t p = start; p < end; p += PAGE_SIZE) {
            uint64_t pte = vmm_pte_raw(p);
            if (pte & PTE_PRESENT) { vmm_set_raw(p, pte & ~(uint64_t)PTE_ACCESSED); n++; }
        }
        return n;
    }
    if (advice != MADV_DONTNEED) return 0;
    (void)start; (void)end;
    return 0;
}

static unsigned long g_madv_unaligned;
static unsigned long g_mprot_unaligned;
static int g_unaligned_lines;
unsigned long app_madv_unaligned(void)  { return g_madv_unaligned; }
unsigned long app_mprot_unaligned(void) { return g_mprot_unaligned; }

static void unaligned_refused(const char *tag, const char *op, unsigned long n,
                              uint64_t addr, uint64_t len, const char *harm) {
    if (g_unaligned_lines >= 8) return;
    g_unaligned_lines++;
    struct app *a = cur();
    kprintf("[%s] REFUSING unaligned %s #%lu at %lx len %lu from pid %d '%s': "
            "%s(2) requires a page-aligned address and returns EINVAL -- it does "
            "not round. %s\n",
            tag, op, n, (unsigned long)addr, (unsigned long)len,
            a ? a->pid : -1, (a && a->title) ? a->title : "?", tag, harm);
}

int app_madvise(uint64_t addr, uint64_t len, int advice) {
    struct app *a_ = cur();
    if (!a_ || !len) return -1;
    if (advice == MADV_PAGEOUT)  return app_swap_out(addr, len);
    if (advice == MADV_COLLAPSE) return app_collapse(addr, len);
    if (advice != MADV_DONTNEED) {
        uint64_t f_ = vma_lock(a_);
        int r_ = app_madvise_nl(addr, len, advice);
        vma_unlock(a_, f_);
        return r_;
    }
    if (addr & (uint64_t)(PAGE_SIZE - 1)) {
        g_madv_unaligned++;
        unaligned_refused("madvise", "MADV_DONTNEED", g_madv_unaligned, addr, len,
                          "Rounding down would discard the page holding the bytes "
                          "BEFORE it, which the caller never asked to drop -- a "
                          "success that destroys live data.");
        return -1;
    }
    uint64_t start = addr;
    uint64_t end   = (addr + len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (end < start) return -1;
    int dropped = 0, sk_novma = 0, sk_locked = 0, sk_shared = 0, sk_absent = 0, cow_dropped = 0;
    while (start < end) {
        uint64_t frames[64]; int nf = 0;
        uint64_t chunk = start + 64ull * PAGE_SIZE;
        if (chunk > end || chunk < start) chunk = end;
        uint64_t f_ = vma_lock(a_);
        for (uint64_t p = start; p < chunk; p += PAGE_SIZE) {
            int in_vma = 0, locked = 0, shared = 0;
            for (int i = 0; i < a_->nvma; i++)
                if (a_->vma[i].len && p >= a_->vma[i].start &&
                    p < a_->vma[i].start + a_->vma[i].len) {
                    in_vma = 1; locked = a_->vma[i].locked; shared = a_->vma[i].shared; break; }
            if (!in_vma) { sk_novma++;  continue; }
            if (locked)  { sk_locked++; continue; }
            if (shared)  { sk_shared++; continue; }
            uint64_t ph = vmm_translate(p);
            if (!ph) { sk_absent++; continue; }
            if (pmm_refcount(ph)) cow_dropped++;
            vmm_unmap(p);
            frames[nf++] = ph;
        }
        vma_unlock(a_, f_);
        if (nf) {
            if (app_tlb_sync(a_)) {
                for (int i = 0; i < nf; i++) { poison_if_last(frames[i]); pmm_free_frame(frames[i]); }
                dropped += nf;
            } else {
                static int told_madv;
                if (!told_madv) { told_madv = 1;
                    kprintf("[madv] %d purged frame(s) LEAKED rather than freed: the shootdown "
                            "did not complete, so another core may still write them\n", nf); }
            }
        }
        start = chunk;
    }
    if (cow_dropped) {
        static int told_cow;
        if (!told_cow) { told_cow = 1;
            kprintf("[madv] MADV_DONTNEED dropped %d COW-shared page(s) that the old "
                    "refcount test would have silently kept -- the caller was promised "
                    "zeroes and would have read stale data (M2106)\n", cow_dropped); }
    }
    if (sk_locked || sk_shared) {
        static int told_skip;
        if (!told_skip) { told_skip = 1;
            kprintf("[madv] MADV_DONTNEED skipped pages: %d mlock'd, %d MAP_SHARED "
                    "(both correct; neither is ours alone to zero)\n", sk_locked, sk_shared); }
    }
    (void)sk_novma; (void)sk_absent;
    return dropped;
}

int app_process_madvise(int pidfd, uint64_t addr, uint64_t len, int advice) {
    struct app *me = cur(); if (!me || len == 0) return -1;
    if (pidfd < 0 || pidfd >= APP_NFD || !me->fd[pidfd].used || me->fd[pidfd].type != 7) return -1;
    struct app *t = app_by_pid(me->fd[pidfd].obj);
    if (!t || t->exited) return -1;
    if (t != me && t->parent != me->pid && me->parent != t->pid) return -1;
    if (advice != MADV_COLD) return -1;
    uint64_t start = addr & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t end   = (addr + len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    int n = 0;
    for (uint64_t p = start; p < end; p += PAGE_SIZE) {
        uint64_t pte = vmm_pte_in(t->cr3, p);
        if (pte & PTE_PRESENT) { vmm_set_pte_in(t->cr3, p, pte & ~(uint64_t)PTE_ACCESSED); n++; }
    }
    return n;
}

static int app_mincore_nl(uint64_t addr, uint64_t len, uint8_t *vec) {
    struct app *a = cur();
    if (!a || len == 0) return -1;
    if (addr & (uint64_t)(PAGE_SIZE - 1)) return -1;
    uint64_t end = addr + ((len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1));
    int idx = 0;
    for (uint64_t p = addr; p < end; p += PAGE_SIZE, idx++) {
        int in_vma = 0;
        for (int i = 0; i < a->nvma; i++)
            if (p >= a->vma[i].start && p < a->vma[i].start + a->vma[i].len) { in_vma = 1; break; }
        if (!in_vma) return -1;
        vec[idx] = vmm_translate(p) ? 1 : 0;
    }
    return 0;
}
int app_mincore(uint64_t addr, uint64_t len, uint8_t *vec) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    int r_ = app_mincore_nl(addr, len, vec);
    vma_unlock(a_, f_);
    return r_;
}

static int app_mlock_set_nl(uint64_t addr, uint64_t len, int lock) {
    struct app *a = cur();
    if (!a || len == 0) return -1;
    uint64_t start = addr & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t end   = (addr + len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (lock && a->rlim_memlock) {
        uint64_t locked_now = 0, newly = 0;
        for (int i = 0; i < a->nvma; i++) {
            if (a->vma[i].locked) { locked_now += a->vma[i].len; continue; }
            uint64_t vs = a->vma[i].start, ve = vs + a->vma[i].len;
            if (start < ve && vs < end) newly += a->vma[i].len;
        }
        if (locked_now + newly > a->rlim_memlock) return -1;
    }
    int any = 0;
    for (int i = 0; i < a->nvma; i++) {
        uint64_t vs = a->vma[i].start, ve = vs + a->vma[i].len;
        if (start < ve && vs < end) { a->vma[i].locked = lock; any = 1; }
    }
    return any ? 0 : -1;
}
static int app_mlock_set(uint64_t addr, uint64_t len, int lock) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    int r_ = app_mlock_set_nl(addr, len, lock);
    vma_unlock(a_, f_);
    return r_;
}

int app_mlock(uint64_t addr, uint64_t len)   { return app_mlock_set(addr, len, 1); }
int app_munlock(uint64_t addr, uint64_t len) { return app_mlock_set(addr, len, 0); }
static int app_mlockall_nl(int flags) {
    struct app *a = cur(); if (!a) return -1;
    if (flags & 1) {
        if (a->rlim_memlock) {
            uint64_t total = 0;
            for (int i = 0; i < a->nvma; i++) total += a->vma[i].len;
            if (total > a->rlim_memlock) return -1;
        }
        for (int i = 0; i < a->nvma; i++) a->vma[i].locked = 1;
    }
    a->mlock_future = (flags & 2) ? 1 : 0;
    return 0;
}
int app_mlockall(int flags) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    int r_ = app_mlockall_nl(flags);
    vma_unlock(a_, f_);
    return r_;
}

static int app_munlockall_nl(void) {
    struct app *a = cur(); if (!a) return -1;
    for (int i = 0; i < a->nvma; i++) a->vma[i].locked = 0;
    a->mlock_future = 0;
    return 0;
}
int app_munlockall(void) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    int r_ = app_munlockall_nl();
    vma_unlock(a_, f_);
    return r_;
}

static int app_mprotect_nl(uint64_t addr, uint64_t len, int prot) {
    if (len == 0) return -1;
    if (addr & (uint64_t)(PAGE_SIZE - 1)) {
        g_mprot_unaligned++;
        unaligned_refused("mprotect", "mprotect", g_mprot_unaligned, addr, len,
                          "Rounding down would change the protection of the page "
                          "holding the bytes BEFORE it -- a success that revokes "
                          "access to memory the caller never named.");
        return -1;
    }
    uint64_t a0 = addr;
    uint64_t end = (addr + len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (end <= a0) return -1;
    struct app *a = cur();
    if (a) for (int i = 0; i < a->nvma; i++)
        if (a->vma[i].sealed && a0 < a->vma[i].start + a->vma[i].len && a->vma[i].start < end) return -1;
    uint64_t flags = (prot & 0x7) ? PTE_USER : 0;
    if (prot & 0x2) flags |= PTE_WRITABLE;
    if (!(prot & 0x4)) flags |= PTE_NX;

    int covered = 0;
    if (a) {
        uint64_t p = a0;
        covered = 1;
        while (p < end) {
            int found = 0;
            for (int i = 0; i < a->nvma; i++) {
                uint64_t s0 = a->vma[i].start, e0 = s0 + a->vma[i].len;
                if (a->vma[i].len && p >= s0 && p < e0) { p = e0; found = 1; break; }
            }
            if (!found) { covered = 0; break; }
        }
    }
    {
        uint8_t np = (uint8_t)(prot & 0x7);
        if (!np) {
            static int told;
            if (told < 4) {
                told++;
                kprintf("[mprotect] %lx+%lx -> PROT_NONE (recorded as none, not as read-only: "
                        "a read of it must FAULT, not answer zeros -- M2060/M2164)\n",
                        (unsigned long)a0, (unsigned long)(end - a0));
            }
        }
        int s1ok = a ? app_vma_split_at(a, a0) : -1;
        int s2ok = a ? app_vma_split_at(a, end) : -1;
        if (a && s1ok == 0 && s2ok == 0) {
            for (int i = 0; i < a->nvma; i++) {
                uint64_t s0 = a->vma[i].start, e0 = s0 + a->vma[i].len;
                if (s0 >= a0 && e0 <= end) {
                    a->vma[i].prot = np;
                    protnote(s0, a->vma[i].len, np, 2, addr, len);
                    if (a->vma[i].file_backed && !(np & VMA_PROT_WRITE))
                        relro_watch(s0, a->vma[i].len);
                }
            }
        } else if (a) {
            static int told;
            if (told < 4) {
                told++;
                kprintf("[mprotect] could not split at %lx/%lx (%d/%d) -- the VMA table is full "
                        "(%d entries). Reporting ENOMEM instead of recording the wrong "
                        "protection.\n", (unsigned long)a0, (unsigned long)end, s1ok, s2ok, a->nvma);
            }
            return -1;
        }
    }
    if (covered) {
        for (uint64_t p = a0; p < end; p += PAGE_SIZE)
            if (vmm_translate(p)) { if (vmm_protect(p, flags) < 0) return -1; }
        app_tlb_sync(a);
        return 0;
    }
    if (end > MMAP_TOP) return -1;
    for (uint64_t p = a0; p < end; p += PAGE_SIZE)
        if (vmm_translate(p)) { if (vmm_protect(p, flags) < 0) return -1; }
    app_tlb_sync(a);
    return 0;
}
int app_mprotect(uint64_t addr, uint64_t len, int prot) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    int r_ = app_mprotect_nl(addr, len, prot);
    vma_unlock(a_, f_);
    return r_;
}

static uint64_t app_ringbuf_nl(uint64_t len) {
    struct app *a = cur();
    if (!a || len == 0) return 0;
    len = (len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t total = len * 2;
    if (total < len) return 0;
    if (vma_full(a)) return 0;
    uint64_t base = 0;
    int vs6 = vma_reserve(a, total, 0, &base);
    if (vs6 < 0) return 0;
    if (base + total > MMAP_TOP || base + total < base) { vma_release(a, vs6); return 0; }
    uint64_t mapped = 0;
    for (uint64_t off = 0; off < len; off += PAGE_SIZE) {
        uint64_t frame = pmm_alloc_frame();
        if (!frame) {
            for (uint64_t u = 0; u < mapped; u += PAGE_SIZE) {
                uint64_t ph = vmm_translate(base + u);
                vmm_unmap(base + len + u); vmm_unmap(base + u);
                if (ph) pmm_free_frame(ph);
            }
            vma_release(a, vs6);
            return 0;
        }
        uint8_t *z = (uint8_t *)hhdm(frame);
        memset(z, 0, PAGE_SIZE);
        if (!pmm_refcountable(frame)) {
            pmm_free_frame(frame);
            for (uint64_t u = 0; u < mapped; u += PAGE_SIZE) {
                uint64_t ph = vmm_translate(base + u);
                vmm_unmap(base + len + u); vmm_unmap(base + u);
                if (ph) pmm_free_frame(ph);
            }
            vma_release(a, vs6);
            return 0;
        }
        vmm_map(base + off, frame, PTE_WRITABLE | PTE_USER | PTE_NX);
        pmm_addref(frame);
        vmm_map(base + len + off, frame, PTE_WRITABLE | PTE_USER | PTE_NX);
        __asm__ volatile("invlpg (%0)" : : "r"(base + off) : "memory");
        __asm__ volatile("invlpg (%0)" : : "r"(base + len + off) : "memory");
        mapped += PAGE_SIZE;
    }
    a->mmap_next = base + total + PAGE_SIZE;
    return base;
}
uint64_t app_ringbuf(uint64_t len) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    uint64_t r_ = app_ringbuf_nl(len);
    vma_unlock(a_, f_);
    return r_;
}

uint64_t app_shm_open(const char *name, uint64_t size) {
    struct app *a = cur();
    if (!a) return 0;
    uint64_t *frames; int np;
    if (shm_get(name, size, &frames, &np) < 0) return 0;
    if (vma_full(a)) return 0;
    uint64_t total = (uint64_t)np * PAGE_SIZE;
    uint64_t base = 0;
    int vs7 = vma_reserve(a, total, 0, &base);
    if (vs7 < 0) return 0;
    if (base + total > MMAP_TOP || base + total < base) { vma_release(a, vs7); return 0; }
    for (int p = 0; p < np; p++) if (!pmm_refcountable(frames[p])) { vma_release(a, vs7); return 0; }
    for (int p = 0; p < np; p++) {
        vmm_map(base + (uint64_t)p * PAGE_SIZE, frames[p], PTE_WRITABLE | PTE_USER | PTE_NX);
        pmm_addref(frames[p]);
        __asm__ volatile("invlpg (%0)" : : "r"(base + (uint64_t)p * PAGE_SIZE) : "memory");
    }
    a->mmap_next = base + total + PAGE_SIZE;
    return base;
}

int g_futex_trace;
static int g_futex_traced;
#define FUTEX_NWAIT 256
static struct { uint64_t key; void *as; void *task; int used; uint64_t uaddr; int val; } g_futex[FUTEX_NWAIT];

static void futex_key_of(uint64_t uaddr, uint64_t *key, void **as) {
    struct app *a = cur();
    int shared = 0;
    if (a) {
        uint64_t f = vma_alloc_lock(a);
        for (int i = 0; i < a->nvma; i++)
            if (uaddr >= a->vma[i].start && uaddr < a->vma[i].start + a->vma[i].len) {
                shared = a->vma[i].shared; break;
            }
        vma_alloc_unlock(a, f);
    }
    if (shared) {
        uint64_t phys = vmm_translate(uaddr & ~(uint64_t)(PAGE_SIZE - 1));
        *key = phys | (uaddr & (PAGE_SIZE - 1));
        *as  = 0;
    } else {
        *key = uaddr;
        *as  = a;
    }
}

static int futex_release(int slot) {
    uint64_t f = irq_save();
    int still_ours = (g_futex[slot].used && g_futex[slot].task == task_self());
    if (still_ours) g_futex[slot].used = 0;
    irq_restore(f);
    return still_ours;
}

void app_futex_forget(void *t) {
    if (!t) return;
    uint64_t f = irq_save();
    for (int i = 0; i < FUTEX_NWAIT; i++)
        if (g_futex[i].used && (void *)g_futex[i].task == t) g_futex[i].used = 0;
    irq_restore(f);
}

#define FUTEX_RING_N 384
struct futex_note { int tid, wake, woke; uint64_t uaddr, key; };
static struct futex_note g_futex_ring[FUTEX_RING_N];
static unsigned long g_futex_ring_i;
static void futex_note(int wake, uint64_t uaddr, uint64_t key, int woke) {
    unsigned long i = __atomic_fetch_add(&g_futex_ring_i, 1, __ATOMIC_RELAXED);
    struct futex_note *e = &g_futex_ring[i % FUTEX_RING_N];
    e->tid = task_current_id(); e->wake = wake; e->uaddr = uaddr; e->key = key; e->woke = woke;
}

void app_futex_dump(void) {
    for (int i = 0; i < FUTEX_NWAIT; i++) {
        if (!g_futex[i].used) continue;
        task_t *wt = (task_t *)g_futex[i].task;
        uint64_t va = g_futex[i].uaddr;
        uint64_t nowp = (wt && wt->cr3) ? vmm_translate_in(wt->cr3, va & ~(uint64_t)(PAGE_SIZE - 1)) : 0;
        int cur = nowp ? *(volatile int *)hhdm(nowp | (va & (PAGE_SIZE - 1))) : 0;
        kprintf("[futex] slot %d key=%lx as=%lx uaddr=%lx task=%d parked because *uaddr==%d; it is %d now%s\n",
                i, g_futex[i].key, (unsigned long)(uintptr_t)g_futex[i].as, va,
                wt ? wt->id : -1, g_futex[i].val, cur,
                nowp ? "" : " -- ITS PAGE IS NOT MAPPED ANY MORE");
    }
    unsigned long n = g_futex_ring_i < FUTEX_RING_N ? g_futex_ring_i : FUTEX_RING_N;
    if (!n) return;
    kprintf("[futex] the last %lu operations (oldest first):\n", n);
    for (unsigned long k = 0; k < n; k++) {
        unsigned long idx = (g_futex_ring_i - n + k) % FUTEX_RING_N;
        int parked = 0;
        for (int i = 0; i < FUTEX_NWAIT; i++)
            if (g_futex[i].used && g_futex[i].key == g_futex_ring[idx].key) { parked = 1; break; }
        kprintf("[futex]   t%d %s uaddr=%lx key=%lx%s%s\n",
                g_futex_ring[idx].tid, g_futex_ring[idx].wake ? "WAKE" : "WAIT",
                g_futex_ring[idx].uaddr, g_futex_ring[idx].key,
                g_futex_ring[idx].wake ? (g_futex_ring[idx].woke ? " -> woke one" : " -> woke NOBODY") : "",
                parked ? "  [a thread is STILL parked on this key]" : "");
    }
}

unsigned long g_tidaddr_unmapped, g_tidaddr_rescued;
static int app_futex_wake_private(uint64_t uaddr, int val) {
    struct app *a = cur();
    uint64_t f = irq_save();
    int woke = 0;
    for (int i = 0; i < FUTEX_NWAIT && woke < val; i++)
        if (g_futex[i].used && g_futex[i].key == uaddr && g_futex[i].as == (void *)a) {
            task_t *wt = (task_t *)g_futex[i].task;
            g_futex[i].used = 0;
            if (wt && task_state_of(wt) != TASK_DEAD) { task_wake(wt); woke++; }
        }
    irq_restore(f);
    if (woke)
        kprintf("[futex] thread exit: tid address %lx was UNMAPPED, woke %d joiner(s) anyway\n",
                (unsigned long)uaddr, woke);
    return woke;
}

long app_futex(uint64_t uaddr, int op, int val, long timeout_ms) {
    if (!vmm_user_ok(uaddr, 4)) return -1;
    if (!vmm_translate(uaddr & ~(uint64_t)(PAGE_SIZE - 1))) return -1;
    uint64_t key; void *as;
    futex_key_of(uaddr, &key, &as);
    if (!key) return -1;

    if (op == FUTEX_WAIT) {
        uint64_t f = irq_save();
        if (*(volatile int *)uaddr != val) { irq_restore(f); return -1; }
        int slot = -1;
        for (int i = 0; i < FUTEX_NWAIT; i++) if (!g_futex[i].used) { slot = i; break; }
        if (slot < 0) {
            static int moaned;
            if (!moaned) { moaned = 1;
                kprintf("[futex] the wait table is FULL (%d slots) -- a wait is being "
                        "reported as a timeout that never waited\n", FUTEX_NWAIT); }
            irq_restore(f); return -1;
        }
        g_futex[slot].key = key; g_futex[slot].as = as; g_futex[slot].task = task_self();
        g_futex[slot].uaddr = uaddr; g_futex[slot].val = val;
        g_futex[slot].used = 1;
        futex_note(0, uaddr, key, 0);
        if (g_futex_trace && g_futex_traced < 240) {
            g_futex_traced++;
            kprintf("[futex] WAIT tid %d uaddr %lx key %lx\n", task_current_id(), uaddr, key);
        }
        irq_restore(f);
        if (timeout_ms >= 0) {
            task_block_timeout(timer_ms() + (uint64_t)timeout_ms);
            int timed_out = futex_release(slot);
            return timed_out ? -1 : 0;
        }
        task_block();
        futex_release(slot);
        return 0;
    }
    if (op == FUTEX_WAKE) {
        uint64_t f = irq_save();
        int woke = 0;
        for (int i = 0; i < FUTEX_NWAIT && woke < val; i++)
            if (g_futex[i].used && g_futex[i].key == key && g_futex[i].as == as) {
                task_t *wt = (task_t *)g_futex[i].task;
                g_futex[i].used = 0;
                if (wt && task_state_of(wt) != TASK_DEAD) { task_wake(wt); woke++; }
            }
        irq_restore(f);
        if (!woke) {
            uint64_t g = irq_save();
            for (int i = 0; i < FUTEX_NWAIT; i++)
                if (g_futex[i].used && g_futex[i].uaddr == uaddr &&
                    (g_futex[i].key != key || g_futex[i].as != as)) {
                    kprintf("[futex] LOST WAKEUP: tid %d woke uaddr %lx (key %lx) and task %d is "
                            "parked on the SAME uaddr under key %lx -- the page moved under it\n",
                            task_current_id(), uaddr, key,
                            g_futex[i].task ? ((task_t *)g_futex[i].task)->id : -1, g_futex[i].key);
                    break;
                }
            irq_restore(g);
        }
        futex_note(1, uaddr, key, woke);
        if (g_futex_trace && g_futex_traced < 240) {
            g_futex_traced++;
            kprintf("[futex] WAKE tid %d uaddr %lx key %lx -> %d\n",
                    task_current_id(), uaddr, key, woke);
        }
        return woke;
    }
    return -1;
}

static uint64_t vma_pte_flags(uint8_t prot) {
    uint64_t f = PTE_USER;
    if (prot & VMA_PROT_WRITE) f |= PTE_WRITABLE;
    if (!(prot & VMA_PROT_EXEC)) f |= PTE_NX;
    return f;
}

static volatile uint64_t g_fault_chain[16][6];
unsigned long g_spurious_faults;
#define FAULT_READAHEAD_PAGES 16
static void app_fault_readahead(struct app *a, const void *vcopy, uint64_t page) {
    const struct { uint64_t start, len; int sealed, uffd, file_backed, locked, huge, shared;
                   uint64_t foff; short fidx; short mfd; uint8_t prot; uint64_t fvalid;
                   unsigned short oline; } *v = vcopy;
    uint64_t first = page + PAGE_SIZE;
    uint64_t vend  = v->start + v->len;
    if (first >= vend) return;
    uint64_t n = (vend - first) / PAGE_SIZE;
    if (n > FAULT_READAHEAD_PAGES) n = FAULT_READAHEAD_PAGES;
    if (!n) return;
    if (v->fvalid) {
        uint64_t voff = first - v->start;
        if (voff >= v->fvalid) return;
        uint64_t avail = (v->fvalid - voff + PAGE_SIZE - 1) / PAGE_SIZE;
        if (n > avail) n = avail;
        if (!n) return;
    }
    uint64_t todo = 0;
    for (todo = 0; todo < n; todo++)
        if (vmm_pte_raw(first + todo * PAGE_SIZE) & PTE_PRESENT) break;
    if (!todo) return;

    uint8_t *buf = kmalloc(todo * PAGE_SIZE);
    if (!buf) return;
    uint64_t voff = first - v->start;
    unsigned long want = todo * PAGE_SIZE;
    if (v->fvalid && voff + want > v->fvalid) want = v->fvalid - voff;
    const char *fp = g_vma_paths[v->fidx];
    __asm__ volatile("sti");
    long got = vfs_pread(fp, buf, want, v->foff + voff);
    __asm__ volatile("cli");
    if (got <= 0) { kfree(buf); return; }

    for (uint64_t k = 0; k < todo; k++) {
        uint64_t off = k * PAGE_SIZE;
        if ((long)off >= got) break;
        uint64_t va = first + off;
        uint64_t frame = pmm_alloc_frame();
        if (!frame) break;
        uint8_t *z = (uint8_t *)hhdm(frame);
        long have = got - (long)off; if (have > PAGE_SIZE) have = PAGE_SIZE;
        for (long b = 0; b < have; b++) z[b] = buf[off + b];
        for (long b = have; b < PAGE_SIZE; b++) z[b] = 0;
        uint64_t mfl = vma_alloc_lock(a);
        if (vmm_pte_raw(va) & PTE_PRESENT) {
            vma_alloc_unlock(a, mfl); pmm_free_frame(frame); break;
        }
        if (vmm_map(va, frame, vma_pte_flags(v->prot)) != 0) {
            vma_alloc_unlock(a, mfl); pmm_free_frame(frame); break;
        }
        vma_alloc_unlock(a, mfl);
        __asm__ volatile("invlpg (%0)" : : "r"(va) : "memory");
        a->majflt++;
        g_readahead_pages++;
        fill_note(va, FILL_READAHEAD, v->foff + voff + off, v->fvalid, (unsigned long)have, have);
    }
    kfree(buf);
}

static int app_fault_handle_inner(uint64_t cr2, uint64_t err);
int app_fault_handle(uint64_t cr2, uint64_t err) {
    task_t *ft = task_self();
    int cpu = (int)(smp_current_cpu() & 15);
    int d = ft ? ft->fault_depth : 0;
    if (d >= 4) {
        kprintf("[fault] RECURSION: refusing at depth %d -- the chain was:\n", d);
        for (int q = 0; q < d && q < 6; q++)
            kprintf("    [%d] %lx\n", q, (unsigned long)g_fault_chain[cpu][q]);
        kprintf("    [%d] %lx (err %lx) <- refused\n", d, cr2, err);
        return 0;
    }
    if (d < 6) g_fault_chain[cpu][d] = cr2;
    if (ft) ft->fault_depth = d + 1;
    int r = app_fault_handle_inner(cr2, err);
    if (ft) ft->fault_depth = d;
    return r;
}

uint64_t g_fsbase_repairs;
uint64_t g_fsbase_wrong;

static int app_fault_handle_inner(uint64_t cr2, uint64_t err) {
    struct app *a = cur();
    if (!a) return 0;
    {
        uint64_t live = 0, cached = 0; int core = -1;
        task_fs_base_live(&live, &cached, &core);
        uint64_t saved = task_fs_base();
        if (saved && live != saved) {
            g_fsbase_wrong++;
            if (g_fsbase_wrong <= 8) {
                int wtid = -1; uint64_t wseq = 0, nowseq = 0, stamp = 0; int scored = -1;
                task_fs_base_last(&wtid, &wseq, &nowseq);
                task_fs_base_stamp(&stamp, &scored);
                kprintf("[fault] ** FS_BASE IS WRONG, not merely zero: tid %d has saved base %p "
                        "and the live MSR says %p (core %d last loaded %p). Every TLS access this "
                        "thread makes reads ANOTHER thread's variables, so the pointers it "
                        "computes belong to someone else. CR2 %lx err %lx. "
                        "This core's last FS write was by tid %d at fs_seq %lu; my base was last "
                        "installed at fs_seq %lu on core %d; %lu FS write(s) have happened "
                        "anywhere since then. **\n",
                        task_current_id(), (void *)saved, (void *)live, core, (void *)cached,
                        (unsigned long)cr2, (unsigned long)err,
                        wtid, (unsigned long)wseq, (unsigned long)stamp, scored,
                        (unsigned long)(nowseq - stamp));
            }
            task_set_fs_base(saved);
            return 1;
        }
    }
    if (cr2 == 0x28 && !(err & 2)) {
        uint64_t live = 0, cached = 0; int core = -1;
        task_fs_base_live(&live, &cached, &core);
        uint64_t saved = task_fs_base();
        if (live == 0 && saved != 0) {
            task_set_fs_base(saved);
            g_fsbase_repairs++;
            if (g_fsbase_repairs <= 4 || (g_fsbase_repairs % 64) == 0)
                kprintf("[fault] FS_BASE REPAIR #%lu: tid %d read %%fs:0x28 with a zero base while "
                        "its saved base is %p (core %d, this core last loaded %p) -- reloaded and "
                        "retried. The write of that zero is still unfound.\n",
                        g_fsbase_repairs, task_current_id(), (void *)saved, core, (void *)cached);
            return 1;
        }
    }
    uint64_t fpage = cr2 & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t pte = vmm_pte_raw(fpage);
    if ((pte & PTE_PRESENT) && (pte & PTE_COW) && (err & 2)) {
        g_flt_cow++;
        uint64_t old = pte & PTE_ADDR_MASK;
        int cow_in_vma = 0, shared_here = 0; uint8_t vprot = 0;
        {   struct app *ca = cur();
            if (ca) {
                uint64_t vfl = vma_lock(ca);
                for (int i = 0; i < ca->nvma; i++)
                    if (ca->vma[i].len && fpage >= ca->vma[i].start &&
                        fpage < ca->vma[i].start + ca->vma[i].len) {
                        shared_here = ca->vma[i].shared; vprot = ca->vma[i].prot; cow_in_vma = 1; break;
                    }
                vma_unlock(ca, vfl);
            }
            if (shared_here && (vprot & VMA_PROT_WRITE)) {
                uint64_t keep = (pte & ~(uint64_t)PTE_COW) | PTE_WRITABLE | PTE_PRESENT;
                vmm_set_raw(fpage, keep);
                g_flt_cow_shared++;
                static int told;
                if (told++ < 4)
                    kprintf("[fault] COW on a MAP_SHARED page at %lx -- restoring write access to "
                            "frame %lx instead of copying it, or this mapping would stop being "
                            "the object it maps (M2209)\n",
                            (unsigned long)fpage, (unsigned long)old);
                return 1;
            }
        }
        if (cow_in_vma && !(vprot & VMA_PROT_WRITE)) return 0;
        {
            uint64_t nf = pmm_alloc_frame();
            if (!nf) return 0;
            uint8_t *s = (uint8_t *)hhdm(old), *d = (uint8_t *)hhdm(nf);
            memcpy(d, s, PAGE_SIZE);
            int won;
            {
                uint64_t cfl = vma_alloc_lock(a);
                uint64_t now = vmm_pte_raw(fpage);
                won = (now & PTE_PRESENT) && (now & PTE_COW) && ((now & PTE_ADDR_MASK) == old);
                if (won)
                    vmm_set_raw(fpage, nf | PTE_PRESENT | (now & (PTE_USER | PTE_NX)) | PTE_WRITABLE);
                vma_alloc_unlock(a, cfl);
            }
            if (!won) {
                pmm_free_frame(nf);
                a->minflt++;
                return 1;
            }
            cow_quarantine(a, old);
        }
        a->minflt++;
        return 1;
    }
    if (!(pte & 1) && (pte & PTE_SWAP)) {
        int slot = (int)(pte >> 12);
        uint64_t frame = pmm_alloc_frame();
        if (!frame) return 0;
        __asm__ volatile("sti");
        int rc = swap_in(slot, frame);
        __asm__ volatile("cli");
        if (rc < 0) { pmm_free_frame(frame); return 0; }
        swap_release(slot);
        vmm_map(fpage, frame, PTE_WRITABLE | PTE_USER | PTE_NX);
        a->majflt++;
        return 1;
    }
    {
        uint64_t cpte0 = vmm_pte_raw(fpage);
        int wants_write0 = (err & 2) != 0, wants_exec0 = (err & 0x10) != 0;
        if ((cpte0 & PTE_PRESENT) && (cpte0 & PTE_USER) &&
            (!wants_write0 || (cpte0 & PTE_WRITABLE)) &&
            (!wants_exec0  || !(cpte0 & PTE_NX))) {
            vmm_invlpg_one(fpage);
            if (!g_spurious_faults)
                kprintf("[fault] SPURIOUS fault at %lx: err=%lx but pte=%lx already permits it "
                        "-- stale TLB entry, invalidated and retried (M2005/M2078)\n", fpage, err, cpte0);
            g_spurious_faults++;
            return 1;
        }
    }
    __typeof__(a->vma[0]) v;
    int have_vma = 0;
    {
        uint64_t fl_ = vma_lock(a);
        for (int i = 0; i < a->nvma; i++)
            if (cr2 >= a->vma[i].start && cr2 < a->vma[i].start + a->vma[i].len) {
                v = a->vma[i]; have_vma = 1; break;
            }
        vma_unlock(a, fl_);
    }
    {
        if (have_vma) {
            uint64_t page = cr2 & ~(uint64_t)(PAGE_SIZE - 1);
            uint64_t cpte = vmm_pte_raw(page);
            if (!(v.prot & (VMA_PROT_READ | VMA_PROT_WRITE | VMA_PROT_EXEC))) {
                static int told;
                if (++told <= 8)
                    kprintf("[fault] access to a PROT_NONE mapping at %lx (vma %lx+%lx) -- "
                            "refusing, not zero-filling\n", cr2, v.start, v.len);
                return 0;
            }
            if (cpte & PTE_PRESENT) {
                int wants_write = (err & 2) != 0, wants_exec = (err & 0x10) != 0;
                if ((!wants_write || (cpte & PTE_WRITABLE)) &&
                    (!wants_exec  || !(cpte & PTE_NX)) &&
                    (cpte & PTE_USER)) {
                    vmm_invlpg_one(page);
                    if (!g_spurious_faults)
                        kprintf("[fault] SPURIOUS fault at %lx: err=%lx but pte=%lx already permits it "
                                "-- stale TLB entry, invalidated and retried (M2005)\n", page, err, cpte);
                    g_spurious_faults++;
                    return 1;
                }
                if ((err & 2) && !(cpte & PTE_WRITABLE)) {
                    if (v.prot & VMA_PROT_WRITE) {
                        vmm_protect(page, vma_pte_flags(v.prot));
                        return 1;
                    }
                    kprintf("[fault] write to a read-only mapping at %lx (vma prot=%d)\n", page, v.prot);
                    return 0;
                }
                if (err & 0x10) {
                    if (v.prot & VMA_PROT_EXEC) {
                        vmm_protect(page, vma_pte_flags(v.prot));
                        return 1;
                    }
                    kprintf("[fault] instruction fetch from a non-executable mapping at %lx (vma prot=%d)\n", page, v.prot);
                    return 0;
                }
                if (page == a->last_fault_page && err == a->last_fault_err) {
                    if (++a->fault_repeat > 64) {
                        kprintf("[fault] UNRESOLVABLE fault looping at %lx err=%lx pte=%lx (vma prot=%d) -- killing\n",
                                page, err, cpte, v.prot);
                        return 0;
                    }
                } else {
                    a->last_fault_page = page; a->last_fault_err = err; a->fault_repeat = 0;
                }
                return 1;
            }
            if (v.huge) {
                uint64_t hpage = cr2 & ~(HUGE_SIZE - 1);
                uint64_t phys = pmm_alloc_contiguous(HUGE_SIZE / PAGE_SIZE, HUGE_SIZE / PAGE_SIZE);
                if (!phys) return 0;
                uint8_t *z = (uint8_t *)hhdm(phys);
                for (uint64_t b = 0; b < HUGE_SIZE; b++) z[b] = 0;
                vmm_map_huge(hpage, phys, PTE_WRITABLE | PTE_USER | PTE_NX);
                for (uint64_t hq = 0; hq < HUGE_SIZE; hq += PAGE_SIZE)
                    fill_note(hpage + hq, FILL_HUGE, 0, 0, HUGE_SIZE, 0);
                a->minflt++;
                return 1;
            }
            if (v.uffd) {
                uint64_t uf = irq_save();
                if (g_uffd.active && a == g_uffd.owner) {
                    g_uffd.addr = page;
                    g_uffd.faulter = task_self();
                    g_uffd.pending = 1;
                    if (g_uffd.monitor_waiting) { task_wake(g_uffd.monitor); g_uffd.monitor_waiting = 0; }
                    irq_restore(uf);
                    for (;;) {
                        uf = irq_save();
                        int pending = g_uffd.pending;
                        irq_restore(uf);
                        if (!pending) break;
                        task_block();
                    }
                    return 1;
                }
                irq_restore(uf);
            }
            uint64_t frame = pmm_alloc_frame();
            if (!frame) {
                static int told;
                if (!told) {
                    told = 1;
                    kprintf("[fault] OUT OF PHYSICAL MEMORY resolving %lx for pid %d "
                            "(%lu KiB free of %lu KiB) -- this is a frame shortage, not a bad access\n",
                            cr2, a->pid,
                            (unsigned long)(pmm_free_bytes() >> 10),
                            (unsigned long)(pmm_total_bytes() >> 10));
                }
                return 0;
            }
            uint8_t *z = (uint8_t *)hhdm(frame);
            memset(z, 0, PAGE_SIZE);
            if (v.file_backed) {
                uint64_t voff = page - v.start;
                uint64_t fileoff = v.foff + voff;
                uint64_t want = PAGE_SIZE;
                if (v.fvalid) {
                    want = (voff >= v.fvalid) ? 0 : v.fvalid - voff;
                    if (want > PAGE_SIZE) want = PAGE_SIZE;
                }
                long g_last_fill_got_local = 0;
                if (want) {
                    __asm__ volatile("sti");
                    const char *fp = (v.fidx >= 0 && v.fidx < g_vma_npath) ? g_vma_paths[v.fidx] : "";
                    extern unsigned long ext2_distrust_events(void);
                    unsigned long dt0 = ext2_distrust_events();
                    long got = vfs_pread(fp, z, want, fileoff);
                    for (int rt = 0; rt < 2 && got < 0; rt++)
                        got = vfs_pread(fp, z, want, fileoff);
                    for (int sr = 0; sr < 8 && got > 0 && (unsigned long)got < want; sr++) {
                        long more = vfs_pread(fp, z + got, want - (unsigned long)got,
                                              fileoff + (unsigned long)got);
                        if (more <= 0) break;
                        got += more;
                    }
                    __asm__ volatile("cli");
                    g_last_fill_got_local = got;
                    if (got <= 0 && v.fvalid && voff < v.fvalid)
                        kprintf("[fault] EMPTY READ filling %lx from %s+%lx: wanted %lu, got %ld -- the page is a HOLE\n",
                                page, fp, (unsigned long)fileoff, (unsigned long)want, got);
                    if (got < 0 && ext2_distrust_events() != dt0 && fp && fp[0] &&
                        g_fill_cachedrop < 16) {
                        g_fill_cachedrop++;
                        vfs_drop_caches_for(fp);
                        unsigned long dt1 = ext2_distrust_events();
                        got = vfs_pread(fp, z, want, fileoff);
                        if (got >= 0) {
                            g_fill_cachedrop_ok++;
                            static int cdtold;
                            if (cdtold++ < 4)
                                kprintf("[fault] %lx from %s+%lx: the read failed three times and "
                                        "then SUCCEEDED after dropping this volume's block cache "
                                        "-- the cache was holding another sector's bytes. (M2223)\n",
                                        page, fp, (unsigned long)fileoff);
                        }
                        dt0 = dt1;
                    }
                    if (got < 0) {
                        struct statx probe;
                        int gone = (vfs_stat(fp, &probe) != 0);
                        if (gone) {
                            extern const char *ext2_pread_why(void);
                            extern unsigned long g_e2pc_neg_hits, g_e2pc_hits, g_e2pc_races;
                            static int whytold;
                            if (whytold++ < 6)
                                kprintf("[fault]   the lookup's reason: %s (path cache: %lu hit(s), "
                                        "%lu NEGATIVE hit(s), %lu race(s))\n",
                                        ext2_pread_why(), g_e2pc_hits, g_e2pc_neg_hits, g_e2pc_races);
                        }
                        if (gone && ext2_distrust_events() != dt0) {
                            gone = 0;
                            g_fill_distrust++;
                            static int dtold;
                            if (dtold++ < 4)
                                kprintf("[fault] %lx from %s+%lx: the read AND the stat both "
                                        "failed, but the filesystem distrusted itself %lu time(s) "
                                        "during them -- so this is a DEVICE failure, not an "
                                        "unlinked file. Refusing rather than zero-filling code. "
                                        "(M2213)\n",
                                        page, fp, (unsigned long)fileoff,
                                        ext2_distrust_events() - dt0);
                        }
                        if (gone && (v.prot & VMA_PROT_EXEC)) {
                            gone = 0;
                            g_fill_exec_refused++;
                            static int xtold;
                            if (xtold++ < 4)
                                kprintf("[fault] %lx from %s+%lx: the path lookup says this file "
                                        "is GONE, but the mapping is EXECUTABLE -- zero-filling it "
                                        "would make the process execute zeros. Refusing. (M2218)\n",
                                        page, fp, (unsigned long)fileoff);
                        }
                        if (gone) {
                            static unsigned long gone_told;
                            g_fill_unlinked++;
                            if (gone_told < 4) {
                                gone_told++;
                                kprintf("[fault] %lx from %s+%lx: the FILE IS GONE (unlinked "
                                        "while mapped -- Linux keeps the inode, this VFS is "
                                        "path-based). Filling with zeros, which is what an "
                                        "unlinked shm mapping legitimately contains.\n",
                                        page, fp, (unsigned long)fileoff);
                            }
                            got = (long)want;
                        }
                    }
                    if (got < 0) {
                        extern const char *ext2_pread_why(void);
                        extern unsigned long g_e2pc_races, g_e2pc_neg_hits, g_e2pc_hits, g_e2pc_ioerrs;
                        extern void ata_error_counts(uint64_t *retries, uint64_t *failures);
                        extern void ata_last_failure(unsigned *stage, unsigned *status, unsigned *error);
                        extern const char *ata_fail_stage_name(void);
                        extern const char *blockdev_fail_why(void);
                        extern unsigned long g_ata_drained_sectors, g_ata_drain_stuck;
                        extern unsigned long g_e2_bad_ptrs;
                        extern unsigned int  g_e2_bad_ptr_val;
                        extern int           g_e2_bad_ptr_level;
                        extern void blockdev_fail_operands(int *dev, uint64_t *lba,
                                                           uint32_t *count, uint64_t *cap);
                        int bdev = -1; uint64_t bdlba = 0, bdcap = 0; uint32_t bdcnt = 0;
                        blockdev_fail_operands(&bdev, &bdlba, &bdcnt, &bdcap);
                        uint64_t artry = 0, afail = 0; ata_error_counts(&artry, &afail);
                        unsigned ast = 0, asr = 0, aer = 0; ata_last_failure(&ast, &asr, &aer);
                        kprintf("[fault] FILL FAILED at %lx from %s+%lx: wanted %lu, got %ld -- "
                                "refusing to map a zero page over code. This is a filesystem "
                                "error, not a bad access, and mapping it anyway is how an "
                                "executable page of a shared library became zeros.\n"
                                "[fault]   ext2 says: %s (path-cache hits %lu, negative hits %lu, "
                                "slot races %lu, lookups spoiled by a device error %lu; "
                                "ATA read retries %lu, ATA reads that failed all retries %lu)\n"
                                "[fault]   the last ATA failure: %s (status %x, error %x)\n"
                                "[fault]   the last BLOCK read refusal: %s\n"
                                "[fault]     blockdev %d, lba %lu, count %u, device capacity %lu "
                                "sectors (%lu MiB)\n"
                                "[fault]   ext2 block pointers rejected as out of range: %lu "
                                "(last was %lu at indirect level %d)\n"
                                "[fault]   stale sectors drained off a drive after an abandoned "
                                "transfer: %lu (%lu drive(s) refused to drain)\n",
                                page, fp, (unsigned long)fileoff, (unsigned long)want, got,
                                ext2_pread_why(), g_e2pc_hits, g_e2pc_neg_hits, g_e2pc_races,
                                g_e2pc_ioerrs, (unsigned long)artry, (unsigned long)afail,
                                ata_fail_stage_name(), asr, aer, blockdev_fail_why(),
                                bdev, (unsigned long)bdlba, bdcnt, (unsigned long)bdcap,
                                (unsigned long)(bdcap >> 11),
                                g_e2_bad_ptrs, (unsigned long)g_e2_bad_ptr_val,
                                g_e2_bad_ptr_level,
                                g_ata_drained_sectors, g_ata_drain_stuck);
                        fill_note(page, FILL_FILE, fileoff, v.fvalid, (unsigned long)want, got);
                        pmm_free_frame(frame);
                        return 0;
                    }
                    if (got > 0 && (unsigned long)got < want &&
                        v.fvalid && voff + want <= v.fvalid)
                        kprintf("[fault] SHORT READ filling %lx from %s+%lx: wanted %lu, got %ld -- "
                                "%lu byte(s) of this page are ZERO and nothing downstream can tell "
                                "that from a page the file genuinely zeroes\n",
                                page, fp, (unsigned long)fileoff, (unsigned long)want, got,
                                want - (unsigned long)got);
                }
                fill_note(page, FILL_FILE, fileoff, v.fvalid, (unsigned long)want, g_last_fill_got_local);
                a->majflt++; g_flt_major++;
            } else {
                fill_note(page, FILL_ANON, 0, 0, 0, 0);
                a->minflt++; g_flt_minor++;
            }
            {
                uint64_t mfl = vma_alloc_lock(a);
                uint64_t now_pte = vmm_pte_raw(page);
                if (now_pte & PTE_PRESENT) {
                    vma_alloc_unlock(a, mfl);
                    pmm_free_frame(frame);
                    return 1;
                }
                vmm_map(page, frame, vma_pte_flags(v.prot));
                vma_alloc_unlock(a, mfl);
            }
            __asm__ volatile("invlpg (%0)" : : "r"(page) : "memory");
            if (v.file_backed && !v.shared && v.fidx >= 0 && v.fidx < g_vma_npath)
                app_fault_readahead(a, &v, page);
            return 1;
        }
    }
    int catches = a->sig_handler[11] && a->sig_handler[11] != APP_SIG_IGN;
    if (catches && a->unmapped_told >= 4) return 0;
    if (catches && ++a->unmapped_told == 4)
        kprintf("[fault] pid %d catches its own SIGSEGV: this is the last UNMAPPED report for it "
                "(a JVM's null checks are faults exactly like these)\n", a->pid);
    {
        uint64_t below = 0, below_end = 0, above = ~0ull;
        uint64_t rfl = vma_lock(a);
        for (int i = 0; i < a->nvma; i++) {
            uint64_t st = a->vma[i].start, en = st + a->vma[i].len;
            if (en <= fpage && en > below_end) { below = st; below_end = en; }
            if (st > fpage && st < above)      { above = st; }
        }
        vma_unlock(a, rfl);
        kprintf("[fault] UNMAPPED %lx err=%lx: no VMA (nearest below %lx-%lx, next above %lx, %d vmas, tid %d)\n",
                fpage, err, below, below_end, above == ~0ull ? 0 : above, a->nvma,
                task_self() ? task_self()->id : -1);
        uint64_t dfl = vma_lock(a);
        int dn = a->nvma; if (dn > 48) dn = 48;
        for (int q = 0; q < dn; q++)
            kprintf("    vma[%d] %lx-%lx prot=%d%s%s\n", q, a->vma[q].start,
                    a->vma[q].start + a->vma[q].len, a->vma[q].prot,
                    a->vma[q].file_backed ? " file" : "", a->vma[q].huge ? " huge" : "");
        vma_unlock(a, dfl);
    }
    return 0;
}

int app_swap_out(uint64_t addr, uint64_t len) {
    struct app *a = cur();
    if (!a || len == 0 || !swap_active()) return -1;
    uint64_t start = addr & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t end   = (addr + len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    int n = 0;
    for (uint64_t p = start; p < end; p += PAGE_SIZE) {
        int in_vma = 0, locked = 0;
        for (int i = 0; i < a->nvma; i++)
            if (p >= a->vma[i].start && p < a->vma[i].start + a->vma[i].len) { in_vma = 1; locked = a->vma[i].locked; break; }
        if (!in_vma || locked) continue;
        uint64_t phys = vmm_translate(p);
        if (!phys || pmm_refcount(phys) != 0) continue;
        int slot = swap_out(phys);
        if (slot < 0) break;
        vmm_set_raw(p, ((uint64_t)slot << 12) | PTE_SWAP);
        if (!app_tlb_sync(a)) {
            vmm_set_raw(p, phys | PTE_PRESENT | PTE_USER | PTE_WRITABLE);
            break;
        }
        pmm_free_frame(phys);
        n++;
    }
    return n;
}

void app_signal_set(int signo, uint64_t handler, uint64_t restorer) {
    struct app *a = cur();
    if (!a || signo <= 0 || signo >= APP_NSIG) return;
    a->sig_handler[signo] = handler;
    a->sig_flags[signo] = 0;
    if (restorer) a->sig_restorer = restorer;
}

void app_sigaction(int signo, uint64_t handler, uint64_t restorer, uint32_t flags) {
    struct app *a = cur();
    if (!a || signo <= 0 || signo >= APP_NSIG) return;
    a->sig_handler[signo] = handler;
    a->sig_flags[signo] = flags;
    if (restorer) a->sig_restorer = restorer;
}
uint64_t app_sig_handler_of(int signo) {
    struct app *a = cur();
    return (a && signo > 0 && signo < APP_NSIG) ? a->sig_handler[signo] : 0;
}
uint32_t app_sig_flags_of(int signo) {
    struct app *a = cur();
    return (a && signo > 0 && signo < APP_NSIG) ? a->sig_flags[signo] : 0;
}
uint64_t app_sig_restorer_of(void) { struct app *a = cur(); return a ? a->sig_restorer : 0; }
uint64_t app_sig_mask_of(int signo) {
    struct app *a = cur();
    return (a && signo > 0 && signo < APP_NSIG) ? a->sig_samask[signo] : 0;
}
void app_sigaction_full(int signo, uint64_t handler, uint64_t restorer, uint32_t flags, uint64_t samask) {
    struct app *a = cur();
    if (!a || signo <= 0 || signo >= APP_NSIG) return;
    a->sig_handler[signo] = handler;
    a->sig_flags[signo] = flags;
    a->sig_samask[signo] = samask & ~((1ull << 9) | (1ull << 19));
    if (restorer) a->sig_restorer = restorer;
}

#define APP_SA_SIGINFO 4u
#define APP_SA_ONSTACK 0x08000000u
void app_set_fault_siginfo(uint64_t addr, int code) {
    struct app *a = cur(); if (!a) return;
    a->sig_fault_addr = addr; a->sig_fault_code = code; a->sig_fault_valid = 1;
}

static struct registers *sig_frame_of(task_t *t) {
    if (!t) return 0;
    if (!t->sig_saved) t->sig_saved = kmalloc(sizeof(struct registers));
    return (struct registers *)t->sig_saved;
}

#define LX_SA_NODEFER            0x40000000u
#define LX_SA_RESETHAND          0x80000000u
#define LX_SS_ONSTACK            1
#define LX_SS_DISABLE            2
#define LX_UC_FP_XSTATE          0x1
#define LX_UC_SIGCONTEXT_SS      0x2
#define LX_UC_STRICT_RESTORE_SS  0x4
#define LX_FP_XSTATE_MAGIC1      0x46505853u
#define LX_FP_XSTATE_MAGIC2      0x46505845u
#define LX_USER_TOP              0x0000800000000000ull

struct lx_sigcontext {
    uint64_t r8, r9, r10, r11, r12, r13, r14, r15;
    uint64_t rdi, rsi, rbp, rbx, rdx, rax, rcx, rsp, rip, eflags;
    uint16_t cs, gs, fs, ss;
    uint64_t err, trapno, oldmask, cr2;
    uint64_t fpstate;
    uint64_t reserved1[8];
};
struct lx_ucontext {
    uint64_t uc_flags, uc_link;
    uint64_t ss_sp; int32_t ss_flags, ss_pad; uint64_t ss_size;
    struct lx_sigcontext mc;
    uint64_t uc_sigmask;
};
struct lx_siginfo {
    int32_t si_signo, si_errno, si_code, si_pad;
    union {
        uint64_t addr;
        struct { int32_t pid; uint32_t uid; uint64_t value; } kill;
        struct { int32_t tid, overrun; uint64_t value; } timer;
        uint8_t raw[112];
    } u;
};
struct lx_rt_sigframe { uint64_t pretcode; struct lx_ucontext uc; struct lx_siginfo info; };
_Static_assert(sizeof(struct lx_sigcontext) == 256, "struct sigcontext is 256 bytes");
_Static_assert(__builtin_offsetof(struct lx_sigcontext, rip) == 16 * 8, "gregs[REG_RIP]");
_Static_assert(__builtin_offsetof(struct lx_sigcontext, err) == 19 * 8, "gregs[REG_ERR]");
_Static_assert(__builtin_offsetof(struct lx_sigcontext, fpstate) == 23 * 8, "mcontext_t.fpregs");
_Static_assert(__builtin_offsetof(struct lx_ucontext, mc) == 40, "uc_mcontext");
_Static_assert(__builtin_offsetof(struct lx_ucontext, uc_sigmask) == 296, "uc_sigmask");
_Static_assert(sizeof(struct lx_siginfo) == 128, "siginfo_t is 128 bytes");
_Static_assert(__builtin_offsetof(struct lx_siginfo, u) == 16, "si_addr / si_pid");
_Static_assert(__builtin_offsetof(struct lx_rt_sigframe, info) == 312, "info follows uc");

static int lx_user_prepare_write(uint64_t addr, uint64_t len) {
    if (!len) return 1;
    if (addr + len < addr || addr + len > LX_USER_TOP) return 0;
    for (uint64_t v = addr & ~0xFFFull; v < addr + len; v += 0x1000) {
        if (!vmm_user_ok(v, 1)) return 0;
        uint64_t pte = vmm_pte_raw(v);
        if (!pte) continue;
        if ((pte & PTE_WRITABLE) && !(pte & PTE_COW)) continue;
        if (!app_fault_handle(v, 7)) return 0;
        pte = vmm_pte_raw(v);
        if (pte && (!(pte & PTE_WRITABLE) || (pte & PTE_COW))) return 0;
    }
    return 1;
}

static int lx_signal_deliver(struct app *a, task_t *th, struct registers *r, int signo) {
    uint32_t fl = a->sig_flags[signo];
    int fault = th->lx_fault_valid && th->lx_fault_signo == signo;
    if (fault && (th->sig_blocked & (1ull << signo))) { th->lx_fault_valid = 0; return 0; }

    uint64_t alt_lo = th->sig_alt_base, alt_hi = th->sig_alt_base + th->sig_alt_size;
    int on_alt = th->sig_alt_size && r->rsp > alt_lo && r->rsp <= alt_hi;
    uint64_t sp = r->rsp - 128;
    if ((fl & APP_SA_ONSTACK) && th->sig_alt_size && !on_alt) sp = alt_hi;
    int xs = task_fpu_is_xsave();
    uint32_t fpimg = xs ? task_fpu_area_size() : 512;
    uint32_t fpspan = fpimg + (xs ? 4 : 0);
    sp = (sp - fpspan) & ~63ull;
    uint64_t fpaddr = sp;
    sp -= sizeof(struct lx_rt_sigframe);
    uint64_t frame = (sp & ~15ull) - 8;
    if (!lx_user_prepare_write(frame, fpaddr + fpspan - frame)) return 0;
    const uint8_t *live = (const uint8_t *)task_fpu_snapshot();
    if (!live) return 0;

    uint8_t *fp = (uint8_t *)fpaddr;
    memcpy(fp, live, fpimg);
    memset(fp + 464, 0, 48);
    if (xs) {
        uint32_t *sw = (uint32_t *)(fp + 464);
        sw[0] = LX_FP_XSTATE_MAGIC1;
        sw[1] = fpspan;
        { extern uint64_t fpu_xcr0(void); *(uint64_t *)(sw + 2) = fpu_xcr0(); }
        sw[4] = fpimg;
        *(uint32_t *)(fp + fpimg) = LX_FP_XSTATE_MAGIC2;
    }

    struct lx_rt_sigframe *f = (struct lx_rt_sigframe *)frame;
    memset(f, 0, sizeof *f);
    f->pretcode = a->sig_restorer;
    f->uc.uc_flags = LX_UC_SIGCONTEXT_SS | LX_UC_STRICT_RESTORE_SS | (xs ? LX_UC_FP_XSTATE : 0);
    f->uc.ss_sp = th->sig_alt_base;
    f->uc.ss_size = th->sig_alt_size;
    f->uc.ss_flags = !th->sig_alt_size ? LX_SS_DISABLE : on_alt ? LX_SS_ONSTACK : 0;
    struct lx_sigcontext *mc = &f->uc.mc;
    mc->r8 = r->r8;   mc->r9 = r->r9;   mc->r10 = r->r10; mc->r11 = r->r11;
    mc->r12 = r->r12; mc->r13 = r->r13; mc->r14 = r->r14; mc->r15 = r->r15;
    mc->rdi = r->rdi; mc->rsi = r->rsi; mc->rbp = r->rbp; mc->rbx = r->rbx;
    mc->rdx = r->rdx; mc->rax = r->rax; mc->rcx = r->rcx; mc->rsp = r->rsp;
    mc->rip = r->rip; mc->eflags = r->rflags;
    mc->cs = (uint16_t)r->cs; mc->ss = (uint16_t)r->ss;
    if (fault) { mc->err = th->lx_fault_err; mc->trapno = th->lx_fault_trapno; mc->cr2 = th->lx_fault_cr2; }
    uint64_t back = th->lx_frame_mask_set ? th->lx_frame_mask : th->sig_blocked;
    mc->oldmask = back >> 1;
    mc->fpstate = fpaddr;
    f->uc.uc_sigmask = back >> 1;

    f->info.si_signo = signo;
    if (fault) {
        f->info.si_code = th->lx_fault_code;
        f->info.u.addr = th->lx_fault_addr;
        th->lx_fault_valid = 0;
    } else {
        f->info.si_code = th->sig_q_code;
        if (th->sig_q_code == -2 ) f->info.u.timer.value = th->sig_q_value;
        else f->info.u.kill.value = th->sig_q_value;
    }

    r->rsp = frame;
    r->rip = a->sig_handler[signo];
    r->rdi = (uint64_t)signo;
    r->rsi = frame + __builtin_offsetof(struct lx_rt_sigframe, info);
    r->rdx = frame + __builtin_offsetof(struct lx_rt_sigframe, uc);
    r->rax = 0;
    r->rflags &= ~((1ull << 10) | (1ull << 8) | (1ull << 16));
    th->sig_blocked |= a->sig_samask[signo] | ((fl & LX_SA_NODEFER) ? 0 : (1ull << signo));
    th->sig_blocked &= ~((1ull << 9) | (1ull << 19));
    if (fl & LX_SA_RESETHAND) { a->sig_handler[signo] = 0; a->sig_flags[signo] &= ~APP_SA_SIGINFO; }
    th->sig_in = 0;
    return 1;
}

static void lx_sigreturn(task_t *th, struct registers *r) {
    struct lx_ucontext uc;
    uint64_t ucp = r->rsp;
    if (!vmm_user_ok(ucp, sizeof uc)) goto bad;
    memcpy(&uc, (const void *)ucp, sizeof uc);
    struct lx_sigcontext *mc = &uc.mc;
    if (mc->rip >= LX_USER_TOP || mc->rsp >= LX_USER_TOP) goto bad;
    if (mc->fpstate && !vmm_user_ok(mc->fpstate, 512)) goto bad;

    r->r8 = mc->r8;   r->r9 = mc->r9;   r->r10 = mc->r10; r->r11 = mc->r11;
    r->r12 = mc->r12; r->r13 = mc->r13; r->r14 = mc->r14; r->r15 = mc->r15;
    r->rdi = mc->rdi; r->rsi = mc->rsi; r->rbp = mc->rbp; r->rbx = mc->rbx;
    r->rdx = mc->rdx; r->rax = mc->rax; r->rcx = mc->rcx; r->rsp = mc->rsp;
    r->rip = mc->rip;
    const uint64_t fix = (1ull << 18) | (1ull << 11) | (1ull << 10) | (1ull << 8) | (1ull << 7)
                       | (1ull << 6) | (1ull << 4) | (1ull << 2) | (1ull << 0) | (1ull << 16);
    r->rflags = (r->rflags & ~fix) | (mc->eflags & fix) | 0x202;
    r->cs = USER_CS;
    r->ss = USER_DS;
    th->sig_blocked = (uc.uc_sigmask << 1) & ~((1ull << 9) | (1ull << 19));
    th->sig_in = 0;

    if (!mc->fpstate) {
        task_fpu_install(0, 0, 0);
    } else {
        const uint8_t *fpu = (const uint8_t *)mc->fpstate;
        const uint32_t *sw = (const uint32_t *)(fpu + 464);
        uint32_t xsz = sw[4];
        if (task_fpu_is_xsave() && sw[0] == LX_FP_XSTATE_MAGIC1 && xsz >= 576
            && xsz <= task_fpu_area_size() && xsz <= sw[1]
            && vmm_user_ok(mc->fpstate, (uint64_t)xsz + 4)
            && *(const uint32_t *)(fpu + xsz) == LX_FP_XSTATE_MAGIC2)
            task_fpu_install(fpu, xsz, 0);
        else
            task_fpu_install(fpu, 512, 1);
    }
    return;
bad:
    kprintf("[signal] pid %d tid %d: rt_sigreturn with an unusable frame at %lx -- killing it, as Linux would\n",
            app_sys_getpid(), task_current_id(), (unsigned long)ucp);
    app_sys_exit(128 + 11);
}

static int lx_addr_in_vma(struct app *a, uint64_t addr) {
    int in = 0;
    uint64_t fl = vma_lock(a);
    for (int i = 0; i < a->nvma && !in; i++)
        if (addr >= a->vma[i].start && addr - a->vma[i].start < a->vma[i].len) in = 1;
    vma_unlock(a, fl);
    return in;
}

int app_fault_signal(struct registers *r, uint64_t cr2) {
    struct app *a = cur();
    task_t *th = task_self();
    int signo = 11, code = 0x80 ;
    uint64_t addr = 0;
    switch (r->int_no) {
    case 0:  signo = 8;  code = 1; addr = r->rip; break;
    case 6:  signo = 4;  code = 2; addr = r->rip; break;
    case 14:
        signo = 11; code = (a && lx_addr_in_vma(a, cr2)) ? 2 : 1; addr = cr2; break;
    case 16: case 19: signo = 8; code = 0; addr = r->rip; break;
    case 17: signo = 7;  code = 1; addr = cr2; break;
    case 11: case 12: signo = 7; break;
    default: break;
    }
    if (!a || !a->lxabi) {
        if (r->int_no == 14) app_set_fault_siginfo(cr2, (r->err_code & 1) ? 2 : 1);
        return 11;
    }
    if (th) {
        th->lx_fault_addr = addr; th->lx_fault_code = code; th->lx_fault_signo = signo;
        th->lx_fault_err = r->err_code; th->lx_fault_trapno = r->int_no;
        th->lx_fault_cr2 = (r->int_no == 14) ? cr2 : 0;
        th->lx_fault_valid = 1;
    }
    return signo;
}

int app_signal_deliver(struct registers *r, int signo) {
    struct app *a = cur();
    task_t *th = task_self();
    if (!a || !th || signo <= 0 || signo >= APP_NSIG) return 0;
    if (a->lxabi) {
        if (!a->sig_handler[signo] || a->sig_handler[signo] == APP_SIG_IGN || !a->sig_restorer) return 0;
        return lx_signal_deliver(a, th, r, signo);
    }
    if (th->sig_in) {
        uint64_t ersp = th->sig_entry_rsp, crsp = r->rsp;
        int escaped = !ersp || crsp > ersp || crsp + (8ull << 20) < ersp;
        if (!escaped) return 0;
        static int told;
        if (told < 4) {
            told++;
            kprintf("[signal] the handler for a previous signal never returned through "
                    "sigreturn (rsp %lx now, %lx at entry) -- it longjmp'd out. Delivering "
                    "signal %d rather than killing a process that has a handler for it.\n",
                    (unsigned long)crsp, (unsigned long)ersp, signo);
        }
        th->sig_in = 0;
        th->sig_saved = 0;
    }
    if (!a->sig_handler[signo] || a->sig_handler[signo] == APP_SIG_IGN || !a->sig_restorer) return 0;
    struct registers *saveto = sig_frame_of(th);
    if (!saveto) return 0;

    uint64_t base_sp = r->rsp;
    if ((a->sig_flags[signo] & APP_SA_ONSTACK) && th->sig_alt_size)
        base_sp = th->sig_alt_base + th->sig_alt_size;

    if (a->sig_flags[signo] & APP_SA_SIGINFO) {
        uint64_t sp = (base_sp - 128) & ~15ull;
        sp -= sizeof(struct registers); sp &= ~15ull; uint64_t mctx_addr = sp;
        sp -= 32; uint64_t si_addr = sp;
        uint64_t ret = (sp & ~15ull) - 8;
        if (!vmm_user_ok(ret, 8) || !vmm_user_ok(mctx_addr, sizeof(struct registers))
            || !vmm_user_ok(si_addr, 32)) return 0;
        *(struct registers *)mctx_addr = *r;
        ((int *)si_addr)[0] = signo;
        ((int *)si_addr)[1] = a->sig_fault_valid ? a->sig_fault_code : th->sig_q_code;
        ((uint64_t *)si_addr)[1] = a->sig_fault_valid ? a->sig_fault_addr : 0;
        a->sig_fault_valid = 0;
        ((uint64_t *)si_addr)[2] = th->sig_q_value;
        *(volatile uint64_t *)ret = a->sig_restorer;
        *saveto = *r;
        th->sig_uctx = mctx_addr;
        th->sig_in = 1;
        r->rsp = ret;
        th->sig_entry_rsp = ret;
        r->rip = a->sig_handler[signo];
        r->rdi = (uint64_t)signo;
        r->rsi = si_addr;
        r->rdx = mctx_addr;
        return 1;
    }

    uint64_t nrsp = ((base_sp - 128) & ~15ull) - 8;
    if (!vmm_user_ok(nrsp, 8)) return 0;
    *saveto = *r;
    th->sig_uctx = 0;
    th->sig_in = 1;

    *(volatile uint64_t *)nrsp = a->sig_restorer;
    r->rsp = nrsp;
    th->sig_entry_rsp = nrsp;
    r->rip = a->sig_handler[signo];
    r->rdi = (uint64_t)signo;
    return 1;
}

static int app_raise_one(struct app *me, struct app *t, int signo);
int app_raise_signal_to(int pid, int signo) {
    struct app *me = cur();
    if (signo <= 0 || signo >= APP_NSIG) return -1;
    if (pid > 0) {
        struct app *t = (me && pid == me->pid) ? me : app_by_pid(pid);
        return t ? app_raise_one(me, t, signo) : -1;
    }
    int grp = pid == 0 ? (me ? me->pgid : 0) : -pid;
    int found = 0, self_dies = 0;
    for (int i = 0; i < MAX_APPS; i++) {
        struct app *t = &apps[i];
        if (!t->used || t->exited || t->zombie) continue;
        if (pid == -1) { if (t == me || t->pid == 1) continue; }
        else if (t->pgid != grp) continue;
        found = 1;
        if (t == me) continue;
        app_raise_one(me, t, signo);
    }
    if (me && !me->exited && pid != -1 && me->pgid == grp)
        self_dies = (app_raise_one(me, me, signo) == 1);
    return found ? self_dies : -1;
}
static int app_raise_one(struct app *me, struct app *t, int signo) {
    if (t->sig_handler[signo] == APP_SIG_IGN) return 0;
    if (t->sig_handler[signo]) { app_request_signal((app_t *)t, signo); return 0; }
    switch (signo) {
    case 1: case 2: case 3: case 4: case 5: case 6: case 7: case 8:
    case 9: case 11: case 13: case 14: case 15: case 24: case 25: case 31:
        if (t == me) return 1;
        t->kill_sig = signo;
        t->kill = 1;
        if (t->task) task_wake((task_t *)t->task);
        return 2;
    default:
        return 0;
    }
}

void app_sigreturn(struct registers *r) {
    struct app *a = cur();
    task_t *th = task_self();
    if (a && th && a->lxabi) { lx_sigreturn(th, r); return; }
    if (!a || !th || !th->sig_in || !th->sig_saved) return;
    *r = *(struct registers *)th->sig_saved;
    th->sig_uctx = 0;
    th->sig_in = 0;
}

long app_sigaltstack(uint64_t ss_sp, uint64_t ss_size) {
    struct app *a = cur(); task_t *th = task_self();
    if (!a || !th) return -1;
    if (ss_size == 0) { th->sig_alt_base = 0; th->sig_alt_size = 0; return 0; }
    if (ss_size < 2048 || !vmm_user_ok(ss_sp, ss_size)) return -1;
    th->sig_alt_base = ss_sp;
    th->sig_alt_size = ss_size;
    return 0;
}

void app_request_signal(app_t *a, int signo) {
    struct app *ap = (struct app *)a;
    if (!ap || signo <= 0 || signo >= APP_NSIG) return;
    if (signo == SIGCONT) { task_cont((task_t *)ap->task); return; }
    if (signo == SIGSTOP || signo == SIGTSTP) {
        kprintf("[app] pid %d STOPPED by signal %d\n", ap->pid, signo);
        task_stop((task_t *)ap->task); return;
    }
    int sigfd = ap->sigfd_armed && (ap->sigfd_mask & (1ull << signo));
    if (!ap->sig_handler[signo] && !sigfd) return;
    uint64_t f = irq_save();
    __atomic_fetch_or(&ap->pending_sigs, (1ull << signo), __ATOMIC_ACQ_REL);
    if (ap->task && !(((task_t *)ap->task)->sig_blocked & (1ull << signo))) task_wake(ap->task);
    else task_wake(ap->task);
    for (int k = 0; k < APP_MAXTHREAD; k++)
        if (ap->thr[k] && ap->thr[k]->state != TASK_DEAD &&
            !(ap->thr[k]->sig_blocked & (1ull << signo)))
            task_wake(ap->thr[k]);
    irq_restore(f);
}

int app_raise_signal_to_thread(int pid, int tid, int signo) {
    struct app *me = cur();
    if (signo <= 0 || signo >= APP_NSIG) return -1;
    struct app *t = (pid <= 0 || (me && pid == me->pid)) ? me : app_by_pid(pid);
    if (!t) return -1;
    task_t *th = 0;
    if (t->task && ((task_t *)t->task)->id == tid) th = (task_t *)t->task;
    if (!th) for (int k = 0; k < APP_MAXTHREAD; k++)
        if (t->thr[k] && t->thr[k]->id == tid) { th = t->thr[k]; break; }
    if (!th) return -1;
    if (th->state == TASK_DEAD) return -1;
    if (t->sig_handler[signo] == APP_SIG_IGN) return 0;
    if (t->sig_handler[signo]) {
        uint64_t f = irq_save();
        __atomic_fetch_or(&th->sig_pending, (1ull << signo), __ATOMIC_ACQ_REL);
        task_wake(th);
        irq_restore(f);
        return 0;
    }
    switch (signo) {
    case 1: case 2: case 3: case 4: case 5: case 6: case 7: case 8:
    case 9: case 11: case 13: case 14: case 15: case 24: case 25: case 31:
        if (th == task_self()) return 1;
        t->kill_sig = signo;
        t->kill = 1;
        if (t->task) task_wake((task_t *)t->task);
        return 2;
    default:
        return 0;
    }
}

uint64_t app_sigprocmask(int how, uint64_t set) {
    struct app *a = cur(); task_t *th = task_self();
    if (!a || !th) return 0;
    uint64_t old = th->sig_blocked;
    switch (how) {
        case 0: th->sig_blocked |= set;  break;
        case 1: th->sig_blocked &= ~set; break;
        case 2: th->sig_blocked = set;   break;
        case 3: break;
        default: break;
    }
    th->sig_blocked &= ~((1ull << 9) | (1ull << 19));
    return old;
}

uint64_t app_sigpending(void) {
    struct app *a = cur();
    task_t *th = task_self();
    return a ? (a->pending_sigs | (th ? th->sig_pending : 0)) : 0;
}

int app_signal_deliverable(void) {
    struct app *a = cur();
    task_t *th = task_self();
    if (!a) return 0;
    uint64_t thp = th ? th->sig_pending : 0;
    uint64_t thb = th ? th->sig_blocked : 0;
    for (int sig = 1; sig < APP_NSIG; sig++)
        if (((a->pending_sigs | thp) & (1ull << sig)) && a->sig_handler[sig] && a->sig_handler[sig] != APP_SIG_IGN && !(thb & (1ull << sig)))
            return 1;
    return 0;
}
long app_sigsuspend(struct registers *r, uint64_t mask) {
    struct app *a = cur();
    if (!a) return -1;
    task_t *th = task_self(); if (!th) return -1;
    uint64_t old = th->sig_blocked;
    th->sig_blocked = mask & ~((1ull << 9) | (1ull << 19));
    for (;;) {
        uint64_t f = irq_save();
        int deliverable = app_signal_deliverable();
        irq_restore(f);
        if (deliverable) break;
        task_block();
        if (!a->used) return -1;
    }
    if (a->lxabi) {
        r->rax = (uint64_t)-4;
        th->lx_frame_mask = old; th->lx_frame_mask_set = 1;
        int entered = app_deliver_pending(r);
        th->lx_frame_mask_set = 0;
        if (!entered) th->sig_blocked = old;
        return -1;
    }
    r->rax = (uint64_t)-1;
    app_deliver_pending(r);
    th->sig_blocked = old;
    return -1;
}

long app_pause(struct registers *r) {
    struct app *a = cur();
    if (!a) return -1;
    { task_t *th = task_self(); return app_sigsuspend(r, th ? th->sig_blocked : 0); }
}

#define SI_USER   0
#define SI_QUEUE  (-1)
#define SI_TIMER  (-2)
static int sigq_peek(struct app *a, int signo) {
    for (int i = 0; i < a->sigq_n; i++) if (a->sigq[i].signo == signo) return i;
    return -1;
}
static void sigq_drop(struct app *a, int i) {
    for (int j = i + 1; j < a->sigq_n; j++) a->sigq[j - 1] = a->sigq[j];
    a->sigq_n--;
}
static int app_sigqueue_to(struct app *t, int signo, uint64_t value, int code) {
    if (!t || signo <= 0 || signo >= APP_NSIG) return -1;
    if (signo == SIGCONT) { task_cont((task_t *)t->task); return 0; }
    if (signo == SIGSTOP || signo == SIGTSTP) {
        kprintf("[app] pid %d STOPPED by signal %d (queued)\n", t->pid, signo);
        task_stop((task_t *)t->task); return 0;
    }
    int sigfd = t->sigfd_armed && (t->sigfd_mask & (1ull << signo));
    if (!t->sig_handler[signo] && !sigfd) return -1;
    if (t->sig_handler[signo]) {
        if (t->sigq_n >= APP_SIGQ_MAX) return -1;
        t->sigq[t->sigq_n].signo = signo;
        t->sigq[t->sigq_n].code  = code;
        t->sigq[t->sigq_n].value = value;
        t->sigq_n++;
    }
    __atomic_fetch_or(&t->pending_sigs, (1ull << signo), __ATOMIC_ACQ_REL);
    task_wake(t->task);
    return 0;
}
int app_sigqueue(int pid, int signo, uint64_t value) {
    return app_sigqueue_to(pid ? app_by_pid(pid) : cur(), signo, value, SI_QUEUE);
}

long app_timer_create(int signo, uint64_t value) {
    struct app *a = cur();
    if (!a || signo <= 0 || signo >= APP_NSIG) return -1;
    for (int i = 0; i < APP_NPTIMER; i++) {
        if (!a->ptimer[i].used) {
            a->ptimer[i].used = 1; a->ptimer[i].signo = signo; a->ptimer[i].value = value;
            a->ptimer[i].next_ms = 0; a->ptimer[i].interval_ms = 0;
            return i;
        }
    }
    return -1;
}
long app_timer_settime(int id, int abs, uint64_t value_ms, uint64_t interval_ms) {
    struct app *a = cur();
    if (!a || id < 0 || id >= APP_NPTIMER || !a->ptimer[id].used) return -1;
    if (value_ms == 0) { a->ptimer[id].next_ms = 0; a->ptimer[id].interval_ms = 0; return 0; }
    a->ptimer[id].next_ms     = abs ? value_ms : timer_ms() + value_ms;
    a->ptimer[id].interval_ms = interval_ms;
    return 0;
}
long app_timer_gettime(int id) {
    struct app *a = cur();
    if (!a || id < 0 || id >= APP_NPTIMER || !a->ptimer[id].used) return -1;
    if (!a->ptimer[id].next_ms) return 0;
    uint64_t now = timer_ms();
    return a->ptimer[id].next_ms > now ? (long)(a->ptimer[id].next_ms - now) : 0;
}
long app_timer_delete(int id) {
    struct app *a = cur();
    if (!a || id < 0 || id >= APP_NPTIMER || !a->ptimer[id].used) return -1;
    a->ptimer[id].used = 0; a->ptimer[id].next_ms = 0; a->ptimer[id].interval_ms = 0;
    return 0;
}
void app_timer_tick(void) {
    uint64_t now = timer_ms();
    for (int p = 0; p < MAX_APPS; p++) {
        struct app *a = &apps[p];
        if (!a->used) continue;
        for (int i = 0; i < APP_NPTIMER; i++) {
            if (!a->ptimer[i].used || !a->ptimer[i].next_ms) continue;
            if (now >= a->ptimer[i].next_ms) {
                app_sigqueue_to(a, a->ptimer[i].signo, a->ptimer[i].value, SI_TIMER);
                if (a->ptimer[i].interval_ms) a->ptimer[i].next_ms += a->ptimer[i].interval_ms;
                else                          a->ptimer[i].next_ms = 0;
            }
        }
    }
}

int app_setpgid(int pid, int pgid) {
    struct app *me = cur(); if (!me) return -1;
    struct app *t = pid ? app_by_pid(pid) : me;
    if (!t) return -1;
    t->pgid = pgid ? pgid : t->pid;
    return 0;
}
int app_getpgid(int pid) { struct app *t = pid ? app_by_pid(pid) : cur(); return t ? t->pgid : -1; }
int app_getsid(int pid)  { struct app *t = pid ? app_by_pid(pid) : cur(); return t ? t->sid : -1; }
int app_setsid(void)     { struct app *me = cur(); if (!me) return -1; me->sid = me->pgid = me->pid; return me->sid; }
int app_tcsetpgrp(int pgid) { fg_pgid = pgid; return 0; }
int app_tcgetpgrp(void)     { return fg_pgid; }
int app_killpg(int pgid, int signo) {
    if (pgid <= 0) return -1;
    int n = 0;
    for (int i = 0; i < MAX_APPS; i++)
        if (apps[i].used && !apps[i].exited && apps[i].pgid == pgid) { app_request_signal(&apps[i], signo); n++; }
    return n;
}

#define SIGALRM 14
void app_set_alarm(uint64_t ticks) {
    struct app *a = cur();
    if (!a) return;
    a->alarm_interval = ticks;
    a->alarm_next = ticks ? timer_ticks() + ticks : 0;
}
void app_alarm_tick(void) {
    task_t *t = task_self();
    if (!t || !t->proc) return;
    struct app *a = (struct app *)t->proc;
    if (!a->alarm_next) return;
    if (timer_ticks() >= a->alarm_next) {
        a->alarm_next = a->alarm_interval ? a->alarm_next + a->alarm_interval : 0;
        app_request_signal(a, SIGALRM);
    }
}
void app_setitimer(uint64_t delay_ticks, uint64_t interval_ticks) {
    struct app *a = cur();
    if (!a) return;
    if (!delay_ticks) { a->alarm_next = 0; a->alarm_interval = 0; return; }
    a->alarm_next = timer_ticks() + delay_ticks;
    a->alarm_interval = interval_ticks;
}
void app_getitimer(uint64_t *remain_ticks, uint64_t *interval_ticks) {
    struct app *a = cur();
    uint64_t now = a ? timer_ticks() : 0;
    if (remain_ticks)   *remain_ticks   = (a && a->alarm_next && a->alarm_next > now) ? a->alarm_next - now : 0;
    if (interval_ticks) *interval_ticks = a ? a->alarm_interval : 0;
}

void app_cpulimit_tick(void) {
    task_t *t = task_self();
    if (!t || !t->proc) return;
    struct app *a = (struct app *)t->proc;
    if (!a->rlim_cpu) return;
    if (t->utime_ms + t->stime_ms < a->rlim_cpu * 1000) return;
    if (timer_ticks() < a->cpulimit_next) return;
    a->cpulimit_next = timer_ticks() + 100;
    app_request_signal(a, SIGXCPU);
}

void app_jail_next(uint32_t promises, const char *path) {
    g_jail_promises = promises;
    int i = 0; if (path) while (path[i] && i < 63) { g_jail_path[i] = path[i]; i++; }
    g_jail_path[i] = 0;
    g_pend_jail = 1;
}

void app_set_traced(app_t *a, int on) { struct app *ap = (struct app *)a; if (ap) ap->traced = on ? 1 : 0; }
int  app_is_traced(app_t *a)          { struct app *ap = (struct app *)a; return ap ? ap->traced : 0; }

int app_deliver_pending(struct registers *r) {
    task_t *t = task_self();
    if (!t || !t->proc) return 0;
    struct app *a = (struct app *)t->proc;
    if (a->kill && a->kill_sig && (r->cs & 3) == 3) {
        if (!a->exit_code) a->exit_code = 128 + a->kill_sig;
        a->exited = 1;
        app_stop_siblings(a);
        task_exit();
    }
    task_t *th = task_self();
    uint64_t thp = th ? th->sig_pending : 0;
    uint64_t thb = th ? th->sig_blocked : 0;
    if (!a->pending_sigs && !thp) return 0;
    if ((r->cs & 3) != 3) return 0;
    for (int sig = 1; sig < APP_NSIG; sig++) {
        int mine = (thp & (1ull << sig)) != 0;
        if (!mine && !(a->pending_sigs & (1ull << sig))) continue;
        if (a->sig_handler[sig] == APP_SIG_IGN) {
            __atomic_fetch_and(&a->pending_sigs, ~(1ull << sig), __ATOMIC_ACQ_REL);
            if (th) __atomic_fetch_and(&th->sig_pending, ~(1ull << sig), __ATOMIC_ACQ_REL);
            continue;
        }
        if (!a->sig_handler[sig]) continue;
        if (thb & (1ull << sig)) continue;
        int qi = sigq_peek(a, sig);
        if (th) {
            th->sig_q_code  = (qi >= 0) ? a->sigq[qi].code  : SI_USER;
            th->sig_q_value = (qi >= 0) ? a->sigq[qi].value : 0;
        }
        if (app_signal_deliver(r, sig)) {
            if (qi >= 0) sigq_drop(a, qi);
            if (sigq_peek(a, sig) < 0) {
                __atomic_fetch_and(&a->pending_sigs, ~(1ull << sig), __ATOMIC_ACQ_REL);
                if (th) __atomic_fetch_and(&th->sig_pending, ~(1ull << sig), __ATOMIC_ACQ_REL);
            }
            return 1;
        }
        return 0;
    }
    return 0;
}

long app_signalfd(uint32_t mask) {
    struct app *a = cur();
    if (!a) return -1;
    a->sigfd_armed = 1;
    a->sigfd_mask |= mask;
    return 0;
}
static int sigfd_pick(struct app *a) {
    for (int s = 1; s < APP_NSIG; s++)
        if ((a->pending_sigs & (1ull << s)) && (a->sigfd_mask & (1ull << s)) && !a->sig_handler[s]) return s;
    return 0;
}
int app_sigfd_ready(app_t *a) { return a && sigfd_pick((struct app *)a) != 0; }
long app_sigfd_read(app_t *a, char *buf, int max) {
    struct app *ap = (struct app *)a;
    if (!ap || max < 4) return -1;
    int s;
    for (;;) {
        uint64_t f = irq_save();
        s = sigfd_pick(ap);
        if (s != 0) __atomic_fetch_and(&ap->pending_sigs, ~(1ull << s), __ATOMIC_ACQ_REL);
        irq_restore(f);
        if (s != 0) break;
        task_block();
        if (!ap->used) return -1;
    }
    int p = 0; char t[6]; int n = 0; int v = s;
    if (!v) t[n++] = '0'; while (v) { t[n++] = (char)('0' + v % 10); v /= 10; }
    while (n) buf[p++] = t[--n];
    buf[p++] = '\n'; buf[p] = 0;
    return p;
}

#define GFX_MAX_W 1024
#define GFX_MAX_H 768

int app_gfx_init(int w, int h) {
    struct app *a = cur();
    if (!a || w <= 0 || h <= 0 || w > GFX_MAX_W || h > GFX_MAX_H) return -1;
    if (a->gfx && (a->gfx_w != w || a->gfx_h != h)) { kfree(a->gfx); a->gfx = 0; }
    if (!a->gfx) {
        a->gfx = kmalloc((size_t)w * (size_t)h * 4);
        if (!a->gfx) return -1;
    }
    a->gfx_w = w; a->gfx_h = h;
    for (int i = 0; i < w * h; i++) a->gfx[i] = 0;
    a->gdirty = 1;
    return 0;
}

int app_gfx_blit(const uint32_t *pixels) {
    app_kill_check();
    struct app *a = cur();
    if (!a || !a->gfx) return -1;
    if (!vmm_user_ok((uint64_t)pixels, (uint64_t)a->gfx_w * (uint64_t)a->gfx_h * 4)) return -1;
    memcpy(a->gfx, pixels, (size_t)a->gfx_w * (size_t)a->gfx_h * 4);
    a->gdirty = 1;
    return 0;
}

int app_gfx_get(app_t *a, uint32_t **buf, int *w, int *h) {
    if (!a || !a->gfx) return 0;
    *buf = a->gfx; *w = a->gfx_w; *h = a->gfx_h;
    return 1;
}

void app_set_rawkb(int on) { struct app *a = cur(); if (a) a->rawkb = on ? 1 : 0; }
void app_set_caret(int on) { struct app *a = cur(); if (a) a->caret_off = on ? 0 : 1; }
int  app_caret_hidden(app_t *a) { return a && a->caret_off; }
int  app_get_rawkb(app_t *a) { return a && a->rawkb; }

static int clampc(int v, int hi) { return v < 0 ? 0 : (v > hi ? hi : v); }

void app_sel_begin(app_t *a, int row, int col) {
    if (!a) return;
    a->sel_r0 = a->sel_r1 = clampc(row, a->rows - 1);
    a->sel_c0 = a->sel_c1 = clampc(col, a->cols);
    a->sel_on = 1; a->gdirty = 1;
}
void app_sel_extend(app_t *a, int row, int col) {
    if (!a || !a->sel_on) return;
    a->sel_r1 = clampc(row, a->rows - 1);
    a->sel_c1 = clampc(col, a->cols);
    a->gdirty = 1;
}
void app_sel_clear(app_t *a) { if (a && a->sel_on) { a->sel_on = 0; a->gdirty = 1; } }

void app_scroll_frac(app_t *a, int num, int den) {
    if (!a || den <= 0) return;
    if (num < 0) num = 0;
    if (num > den) num = den;
    int v = a->sb_count * (den - num) / den;
    if (v < 0) v = 0;
    if (v > a->sb_count) v = a->sb_count;
    if (v != a->view) { a->view = v; a->gdirty = 1; }
}

void app_sel_word(app_t *a, int row, int col) {
    if (!a || row < 0 || row >= a->rows) return;
    if (col < 0) col = 0;
    if (col >= a->cols) col = a->cols - 1;
    if (app_cell(a, row, col) == ' ') { app_sel_clear(a); return; }
    int s = col, e = col;
    while (s > 0 && app_cell(a, row, s - 1) != ' ') s--;
    while (e < a->cols - 1 && app_cell(a, row, e + 1) != ' ') e++;
    a->sel_r0 = a->sel_r1 = row; a->sel_c0 = s; a->sel_c1 = e + 1;
    a->sel_on = 1; a->gdirty = 1;
    app_sel_commit(a);
}

void app_sel_commit(app_t *a) {
    if (!a || !a->sel_on) return;
    if (a->sel_r0 == a->sel_r1 && a->sel_c0 == a->sel_c1) {
        app_sel_clear(a); return;
    }
    int r0, c0, r1, c1; sel_ordered(a, &r0, &c0, &r1, &c1);
    char buf[CLIP_MAX]; int n = 0;
    for (int r = r0; r <= r1 && r < a->rows && n < CLIP_MAX - 1; r++) {
        if (r < 0) continue;
        int cs = (r == r0) ? c0 : 0, ce = (r == r1) ? c1 : a->cols;
        int lineend = n;
        for (int c = cs; c < ce && c < a->cols && n < CLIP_MAX - 1; c++) {
            char ch = app_cell(a, r, c);
            buf[n++] = ch;
            if (ch != ' ') lineend = n;
        }
        n = lineend;
        if (r < r1 && n < CLIP_MAX - 1) buf[n++] = '\n';
    }
    clip_set(buf, n);
}

void app_paste(app_t *a) {
    if (!a) return;
    a->paste_len = 0;
    int n;
    if (a->bracket_paste) {
        static const char pre[] = "\x1b[200~", post[] = "\x1b[201~";
        int pl = (int)sizeof pre - 1, sl = (int)sizeof post - 1;
        int room = (int)sizeof a->pastebuf - pl - sl - 1;
        char tmp[CLIP_MAX];
        int m = clip_get(tmp, sizeof tmp);
        if (m > room) m = room;
        int k = 0;
        for (int i = 0; i < pl; i++) a->pastebuf[k++] = pre[i];
        for (int i = 0; i < m; i++)  a->pastebuf[k++] = tmp[i];
        for (int i = 0; i < sl; i++) a->pastebuf[k++] = post[i];
        n = k;
    } else {
        n = clip_get(a->pastebuf, sizeof a->pastebuf);
    }
    a->paste_pos = 0;
    a->paste_len = n;
    if (a->view) { a->view = 0; a->gdirty = 1; }
    task_wake(a->task);
}

void app_key_raw(app_t *a, unsigned short ev) {
    int n = (a->rqh + 1) % 64;
    if (n != a->rqt) { a->rawiq[a->rqh] = ev; a->rqh = n; }
}

void app_set_mouse(app_t *a, int x, int y, int btn) {
    if (!a) return;
    a->ms_x = x; a->ms_y = y; a->ms_btn = btn;
}

long app_get_mouse(void) {
    struct app *a = cur();
    if (!a) return 0;
    return ((long)(a->ms_btn & 0x7) << 32)
         | ((long)(a->ms_y & 0xFFFF) << 16)
         | ((long)(a->ms_x & 0xFFFF));
}

void app_add_mouse_rel(app_t *a, int dx, int dy) {
    if (!a) return;
    a->ms_dx += dx; a->ms_dy += dy;
}

long app_get_mouse_rel(void) {
    struct app *a = cur();
    if (!a) return 0;
    int dx = a->ms_dx, dy = a->ms_dy;
    a->ms_dx = 0; a->ms_dy = 0;
    return ((long)(uint32_t)dy << 32) | (long)(uint32_t)dx;
}

int app_sys_getkbevent(void) {
    struct app *a = cur();
    if (!a || a->rqh == a->rqt) return -1;
    unsigned short ev = a->rawiq[a->rqt];
    a->rqt = (a->rqt + 1) % 64;
    return (int)ev;
}

int  app_sys_getpid(void) { return cur()->pid; }
int  app_sys_getppid(void) { struct app *a = cur(); return a ? a->parent : 0; }
void app_sys_clear(void)  { grid_clear(cur()); }
void app_setcolor(int idx) { struct app *a = cur(); if (a) a->curcol = (uint8_t)(idx & 15); }
static void app_stop_siblings(struct app *a) {
    if (!a) return;
    if (a->lxcalls)
        kprintf("[app] pid %d: exit_group from thread %d -- stopping every sibling\n",
                a->pid, task_current_id());
    for (int i = 0; i < APP_MAXTHREAD; i++) {
        task_t *t = a->thr[i];
        if (t && t != task_self()) { app_futex_forget(t); task_stop(t); }
    }
    if (a->task && a->task != task_self()) { app_futex_forget(a->task); task_stop(a->task); }
}

void app_sys_exit(int code) {
    struct app *a = cur();
    a->exit_code = code; a->exited = 1;
    app_futex_forget(task_self());
    app_fd_release(a);
    app_stop_siblings(a);
    app_vfork_release((app_t *)a);
    task_exit();
}
#define CORE_MAX (2u * 1024 * 1024)
static void cd_p16(uint8_t *b, uint16_t v) { b[0] = (uint8_t)v; b[1] = (uint8_t)(v >> 8); }
static void cd_p32(uint8_t *b, uint32_t v) { for (int i = 0; i < 4; i++) b[i] = (uint8_t)(v >> (8 * i)); }
static void cd_p64(uint8_t *b, uint64_t v) { for (int i = 0; i < 8; i++) b[i] = (uint8_t)(v >> (8 * i)); }

void app_core_dump(struct registers *r) {
    task_t *t = task_self();
    struct app *a = t ? (struct app *)t->proc : 0;
    if (!a || !r) return;

    const int REGMAX = 2 + APP_MAXVMA;
    struct cd_reg { uint64_t va, len; };
    struct cd_reg *reg = (struct cd_reg *)kmalloc((uint64_t)REGMAX * sizeof *reg);
    if (!reg) return;
    int nreg = 0;
    uint64_t sp = r->rsp & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t stop = USTACK_BASE + (uint64_t)USTACK_PAGES * PAGE_SIZE;
    if (sp >= USTACK_BASE && sp < stop) { reg[nreg].va = sp; reg[nreg].len = stop - sp; nreg++; }
    if (a->heap_end > UHEAP_BASE) { reg[nreg].va = UHEAP_BASE; reg[nreg].len = a->heap_end - UHEAP_BASE; nreg++; }
    for (int i = 0; i < a->nvma && nreg < REGMAX; i++) {
        reg[nreg].va = a->vma[i].start; reg[nreg].len = a->vma[i].len; nreg++;
    }

    uint64_t core_cap = (a->rlim_core && a->rlim_core < CORE_MAX) ? a->rlim_core : CORE_MAX;
    const int NOTESZ = 12 + 8 + 336;
    int phnum = 1 + nreg;
    uint64_t off_note = 64 + (uint64_t)phnum * 56;
    uint64_t off_data = off_note + NOTESZ;
    uint64_t total = off_data; for (int i = 0; i < nreg; i++) total += reg[i].len;
    if (total > core_cap) {
        nreg = (nreg >= 1) ? 1 : 0; phnum = 1 + nreg;
        off_note = 64 + (uint64_t)phnum * 56; off_data = off_note + NOTESZ;
        total = off_data + (nreg ? reg[0].len : 0);
        if (total > core_cap) { kfree(reg); return; }
    }
    uint8_t *buf = kzalloc(total);
    if (!buf) { kfree(reg); return; }

    buf[0] = 0x7F; buf[1] = 'E'; buf[2] = 'L'; buf[3] = 'F';
    buf[4] = 2; buf[5] = 1; buf[6] = 1;
    cd_p16(buf + 16, 4);    cd_p16(buf + 18, 62);
    cd_p32(buf + 20, 1);    cd_p64(buf + 32, 64);
    cd_p16(buf + 52, 64);   cd_p16(buf + 54, 56);
    cd_p16(buf + 56, (uint16_t)phnum);

    uint8_t *ph = buf + 64;
    cd_p32(ph + 0, 4);
    cd_p64(ph + 8, off_note); cd_p64(ph + 32, NOTESZ);
    uint64_t doff = off_data;
    for (int i = 0; i < nreg; i++) {
        uint8_t *p = buf + 64 + (uint64_t)(1 + i) * 56;
        cd_p32(p + 0, 1);  cd_p32(p + 4, 6);
        cd_p64(p + 8, doff); cd_p64(p + 16, reg[i].va);
        cd_p64(p + 32, reg[i].len); cd_p64(p + 40, reg[i].len);
        cd_p64(p + 48, PAGE_SIZE);
        doff += reg[i].len;
    }

    uint8_t *n = buf + off_note;
    cd_p32(n + 0, 5); cd_p32(n + 4, 336); cd_p32(n + 8, 1);
    n[12] = 'C'; n[13] = 'O'; n[14] = 'R'; n[15] = 'E';
    uint8_t *pr = n + 20 + 112;
    uint64_t gp[27] = { r->r15, r->r14, r->r13, r->r12, r->rbp, r->rbx, r->r11, r->r10,
                        r->r9, r->r8, r->rax, r->rcx, r->rdx, r->rsi, r->rdi, r->rax ,
                        r->rip, r->cs, r->rflags, r->rsp, r->ss, 0, 0, 0, 0, 0, 0 };
    for (int i = 0; i < 27; i++) cd_p64(pr + i * 8, gp[i]);

    for (int i = 0; i < nreg; i++) {
        uint64_t fo = off_data; for (int k = 0; k < i; k++) fo += reg[k].len;
        uint8_t *dst = buf + fo;
        for (uint64_t o = 0; o < reg[i].len; o += PAGE_SIZE) {
            uint64_t phys = vmm_translate(reg[i].va + o);
            if (!phys) continue;
            uint8_t *src = (uint8_t *)hhdm(phys);
            uint64_t n2 = reg[i].len - o; if (n2 > PAGE_SIZE) n2 = PAGE_SIZE;
            for (uint64_t b = 0; b < n2; b++) dst[o + b] = src[b];
        }
    }

    tmpfs_write("core", buf, total);
    kfree(buf);
    kfree(reg);
    kprintf("[core] wrote /tmp/core (%lu bytes) for pid %d at rip=%p\n",
            (unsigned long)total, a->pid, (void *)r->rip);
}

void app_fault_current(struct registers *r) {
    struct app *a = (struct app *)task_self()->proc;
    if (a && r) app_core_dump(r);
    if (a) {
        a->exited = 1;
        a->exit_code = 139;
        a->kill_sig = 11;
        { task_t *ft = task_self();
          if (a->lxabi && ft && ft->lx_fault_signo > 0) {
              a->exit_code = 128 + ft->lx_fault_signo;
              a->kill_sig  = ft->lx_fault_signo;
          } }
        app_stop_siblings(a);
        app_vfork_release((app_t *)a);
    }
    task_exit();
}

static long oom_score(struct app *a) {
    if (!a || !a->used || a->exited || a->zombie) return -1;
    if (a->oom_adj <= -1000) return -1;
    vmm_wss_t w; vmm_wss(a->cr3, &w);
    return (long)w.resident + (long)a->oom_adj * 256;
}
int app_oom_kill(void) {
    struct app *me = cur();
    struct app *victim = 0; long best = -1;
    for (int i = 0; i < MAX_APPS; i++) {
        struct app *a = &apps[i];
        if (a == me) continue;
        long s = oom_score(a);
        if (s > best) { best = s; victim = a; }
    }
    if (!victim) return -1;
    victim->kill_sig = 9;
    victim->kill = 1;
    if (victim->task) task_wake((task_t *)victim->task);
    kprintf("[oom] reclaiming memory: killed pid %d (score %ld pages)\n", victim->pid, best);
    return victim->pid;
}
long app_oom(int cmd, int arg) {
    struct app *a = cur(); if (!a) return -1;
    if (cmd == 0) { a->oom_adj = arg; return 0; }
    if (cmd == 1) return app_oom_kill();
    if (cmd == 2) { struct app *t = app_by_pid(arg); return t ? oom_score(t) : -1; }
    return -1;
}
long app_oom_score_of(app_t *a) { return oom_score((struct app *)a); }
int  app_oom_adj_get(app_t *a) { struct app *p = (struct app *)a; return p ? p->oom_adj : 0; }
void app_oom_adj_set(app_t *a, int v) { struct app *p = (struct app *)a; if (p) { if (v < -1000) v = -1000; if (v > 1000) v = 1000; p->oom_adj = v; } }

int app_sys_history(char *buf, int max) {
    if (max <= 0) return 0;
    struct app *a = cur();
    int p = 0;
    for (int i = 0; i < a->hist_n; i++) {
        const char *h = a->hist[i];
        char line[112];
        int q = 0;
        line[q++] = ' '; line[q++] = ' ';
        int v = i + 1; char num[4]; int k = 0;
        do { num[k++] = (char)('0' + v % 10); v /= 10; } while (v && k < 4);
        while (k) line[q++] = num[--k];
        line[q++] = ' '; line[q++] = ' ';
        for (int j = 0; h[j] && q < (int)sizeof(line) - 1; j++) line[q++] = h[j];
        line[q++] = '\n';
        for (int j = 0; j < q && p + 1 < max; j++) buf[p++] = line[j];
    }
    buf[p < max ? p : max - 1] = 0;
    return p;
}

static void app_trampoline(void) {
    task_finish_switch();
    struct app *a = cur();
    enter_user(a->entry, a->ustack);
}

static int app_vma_add_mapped(struct app *a, const char *path, uint64_t addr, uint64_t len,
                              uint64_t foff, uint64_t fvalid, int prot) {
    if (!a || !len || vma_full(a)) return 0;
    int vs8; VMA_NEW(a, vs8);
    a->vma[vs8].start = addr;
    a->vma[vs8].len   = len;
    vma_published(a, vs8);
    a->vma[vs8].prot  = (uint8_t)(prot & 0x7);
    if (path) {
        a->vma[vs8].file_backed = 1;
        a->vma[vs8].foff = foff;
        a->vma[vs8].fvalid = fvalid;
        a->vma[vs8].fidx = vma_intern_path(path);
        if (a->vma[vs8].fidx < 0) return 0;
    }

    return 1;
}

static uint64_t app_load_mapped(struct app *a, const char *path, const void *hdr, uint64_t hdrsz, uint64_t imgsz) {
    elf_pt_load_t segs[8];
    unsigned long entry = 0, phoff = 0, bias = 0; unsigned phent = 0, phnum = 0;
    int n = elf_pt_loads(hdr, hdrsz, imgsz, segs, 8, &entry, &bias, &phoff, &phent, &phnum);
    if (n <= 0) { kprintf("[mapload] %s: elf_pt_loads -> %d (hdrsz=%lu imgsz=%lu)\n", path, n, hdrsz, imgsz); return 0; }
    for (int i = 0; i < n; i++) {
        uint64_t va = bias + segs[i].vaddr;
        if ((va & (PAGE_SIZE - 1)) != (segs[i].file_off & (PAGE_SIZE - 1))) { kprintf("[mapload] seg %d: va %lx vs off %lx misaligned\n", i, va, segs[i].file_off); return 0; }
        uint64_t vstart = va & ~(uint64_t)(PAGE_SIZE - 1);
        uint64_t fstart = segs[i].file_off & ~(uint64_t)(PAGE_SIZE - 1);
        uint64_t fend = (va + segs[i].filesz + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
        uint64_t mend = (va + segs[i].memsz  + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
        int prot = ((segs[i].flags & 0x4) ? VMA_PROT_READ  : 0)
                 | ((segs[i].flags & 0x2) ? VMA_PROT_WRITE : 0)
                 | ((segs[i].flags & 0x1) ? VMA_PROT_EXEC  : 0);
        if (!prot) prot = VMA_PROT_READ;
        if (fend > vstart) {
            uint64_t fvalid = (va - vstart) + segs[i].filesz;
            if (!app_vma_add_mapped(a, path, vstart, fend - vstart, fstart, fvalid, prot)) { kprintf("[mapload] seg %d: vma add failed (nvma=%d)\n", i, a->nvma); return 0; }
        }
        if (mend > fend)
            if (!app_vma_add_mapped(a, 0, fend, mend - fend, 0, 0, prot)) return 0;
    }
    return bias + entry;
}

app_t *app_spawn(const void *elf, const char *title, uint64_t elfsz) {
    if (!elf) return 0;
    struct app *a = app_slot_claim();
    if (!a) return 0;

    memset(a, 0, sizeof(*a));
    a->used = 1;
    app_slot_publish(a);
        app_fd_claims_reset(a);
    a->pid = app_new_pid();
    a->pgid = a->sid = a->pid;
    if (g_pend_out_to || g_pend_parent) {
        a->out_to = g_pend_out_to;
        if (g_pend_parent) a->parent = g_pend_parent;
        g_pend_out_to = 0; g_pend_parent = 0;
    }
    if (g_pend_linux) for (int q = 0; q < 3; q++) {
        a->fd[q].used = 1; a->fd[q].type = 14; a->fd[q].obj = 0;
        a->fd[q].off = 0; a->fd[q].cloexec = 0; a->fd[q].nonblock = 0;
    }
    int ti = 0; if (title) while (title[ti] && ti < 23) { a->titlebuf[ti] = title[ti]; ti++; }
    a->titlebuf[ti] = 0;
    a->title = a->titlebuf;
    int ei = 0; if (title) while (title[ei] && ei < (int)sizeof a->exe_path - 1) { a->exe_path[ei] = title[ei]; ei++; }
    a->exe_path[ei] = 0;
    measure_extend(PCR_APPS, elf, elf_image_size(elf, elfsz), a->title);
    if (g_have_pend) {
        int ai = 0; while (g_pend_arg[ai] && ai < 127) { a->launch_arg[ai] = g_pend_arg[ai]; ai++; }
        a->launch_arg[ai] = 0; g_have_pend = 0;
    }
    if (g_pend_jail) {
        a->promises = g_jail_promises; a->pledged = 1;
        if (g_jail_path[0]) {
            int pi = 0; while (g_jail_path[pi] && pi < (int)sizeof a->uv[0].path - 1) { a->uv[0].path[pi] = g_jail_path[pi]; pi++; }
            a->uv[0].path[pi] = 0; a->uv[0].perms = UV_R | UV_W; a->nuv = 1; a->uv_active = 1;
        }
        g_pend_jail = 0;
    }
    int take_linux = g_pend_linux;
    g_pend_linux = 0;
    a->lxabi = take_linux;
    char mappath[VFS_PATH_MAX];
    { int mi = 0; while (g_pend_mappath[mi] && mi < VFS_PATH_MAX - 1) { mappath[mi] = g_pend_mappath[mi]; mi++; }
      mappath[mi] = 0; g_pend_mappath[0] = 0; }
    grid_clear(a);
    a->cr3 = vmm_create_address_space();
    if (!a->cr3) { a->used = 0; return 0; }
    vdso_map(a->cr3);

    uint64_t flags;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(flags) :: "memory");
    uint64_t old = task_cr3_borrow(a->cr3);

    elf_lazy_range_t lazy[4]; int nlazy = 0;
    if (mappath[0]) a->entry = app_load_mapped(a, mappath, elf, elfsz, g_pend_mapsize);
    else            a->entry = elf_load(elf, elfsz, lazy, 4, &nlazy);
    if (!a->entry) goto fail_in_space;
    for (int li = 0; li < nlazy && !vma_full(a); li++) {
        int vs9; VMA_NEW(a, vs9);
        a->vma[vs9].start = lazy[li].start; a->vma[vs9].len = lazy[li].len;
        a->vma[vs9].sealed = 0; a->vma[vs9].uffd = 0;
        a->vma[vs9].file_backed = 0; a->vma[vs9].locked = 0; a->vma[vs9].huge = 0;

    }

    for (int i = USTACK_PAGES - USTACK_EAGER; i < USTACK_PAGES; i++) {
        uint64_t frame = pmm_alloc_frame();
        if (!frame) goto fail_in_space;
        if (vmm_map(USTACK_BASE + (uint64_t)i * PAGE_SIZE, frame,
                    PTE_WRITABLE | PTE_USER | PTE_NX) != 0) {
            pmm_free_frame(frame);
            goto fail_in_space;
        }
    }
    if (!vma_full(a)) {
        int vs10; VMA_NEW(a, vs10);
        a->vma[vs10].start = USTACK_BASE + PAGE_SIZE;
        a->vma[vs10].len   = (uint64_t)(USTACK_PAGES - 1 - USTACK_EAGER) * PAGE_SIZE;
        a->vma[vs10].sealed = 0; a->vma[vs10].uffd = 0;
        a->vma[vs10].file_backed = 0; a->vma[vs10].locked = 0; a->vma[vs10].huge = 0;
        a->vma[vs10].prot = VMA_PROT_READ | VMA_PROT_WRITE;

    }
    a->ustack = USTACK_BASE + USTACK_PAGES * PAGE_SIZE;
    uint64_t prog_entry = a->entry;

    if (take_linux) {
        const char *startcwd = "/disk2";
        { const char *pre = "/disk2"; int k = 0;
          while (pre[k] && g_pend_lxcwd[k] == pre[k]) k++;
          if (!pre[k] && (g_pend_lxcwd[k] == 0 || g_pend_lxcwd[k] == '/')) startcwd = g_pend_lxcwd; }
        vfs_cwd_set_for(a, startcwd);
        { int k = 0; while (startcwd[k] && k < (int)sizeof a->cwd_path - 1) { a->cwd_path[k] = startcwd[k]; k++; } a->cwd_path[k] = 0; }
        static const char *argv0[2 + LX_PEND_ARGS], *envp0[48];
        argv0[0] = g_pend_lxpath;
        { const char *pre = "/disk2"; int k = 0;
          while (pre[k] && g_pend_lxpath[k] == pre[k]) k++;
          if (!pre[k] && g_pend_lxpath[k] == '/') argv0[0] = g_pend_lxpath + k; }
        int an = 1;
        for (int i = 0; i < g_pend_lxargc && an < 1 + LX_PEND_ARGS; i++) argv0[an++] = g_pend_lxargs[i];
        if (an == 1 && a->launch_arg[0]) argv0[an++] = a->launch_arg;
        argv0[an] = 0;
        g_pend_lxargc = 0;
        envp0[0] = "PATH=/bin:/usr/bin"; envp0[1] = "HOME=/root"; envp0[2] = "TERM=xterm-256color";
        envp0[3] = "LD_LIBRARY_PATH=/usr/lib64:/lib64:/usr/lib/gcc/x86_64-pc-linux-gnu/15:/usr/lib64/binutils/x86_64-pc-linux-gnu/2.46.0";
        envp0[4] = "XDG_RUNTIME_DIR=/run";
        envp0[5] = "WAYLAND_DISPLAY=wayland-0";
        envp0[6]  = "GDK_BACKEND=wayland";
        envp0[7]  = "MOZ_ENABLE_WAYLAND=1";
        envp0[8]  = "MOZ_DISABLE_CONTENT_SANDBOX=1";
        envp0[9]  = "MOZ_DISABLE_GMP_SANDBOX=1";
        envp0[10] = "MOZ_DISABLE_RDD_SANDBOX=1";
        envp0[11] = "MOZ_DISABLE_SOCKET_PROCESS=1";
        envp0[12] = "XDG_CONFIG_HOME=/root/.config";
        envp0[13] = "XDG_CACHE_HOME=/root/.cache";
        envp0[14] = "XDG_DATA_HOME=/root/.local/share";
        envp0[15] = "FONTCONFIG_PATH=/etc/fonts";
        envp0[16] = "LANG=C.UTF-8";
        envp0[17] = "MOZ_DISABLE_WAYLAND_PROXY=1";
        {   extern int g_wl_drm_enable;
        if (virtio_gpu_has_3d() && g_wl_drm_enable) {
            envp0[18] = "LIBGL_ALWAYS_SOFTWARE=0";
            envp0[19] = "MOZ_ACCELERATED=1";
            envp0[20] = "MOZ_X11_EGL=0";
            envp0[21] = "MOZ_DISABLE_GPU_PROCESS=1";
            envp0[22] = "MOZ_WEBRENDER_SOFTWARE=1";
        } else {
            envp0[18] = "LIBGL_ALWAYS_SOFTWARE=1";
            envp0[19] = "MOZ_ACCELERATED=0";
            envp0[20] = "MOZ_X11_EGL=0";
            envp0[21] = "MOZ_DISABLE_GPU_PROCESS=1";
            envp0[22] = "MOZ_WEBRENDER_SOFTWARE=1";
        }   }
        envp0[23] = "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1";

        envp0[24] = "NO_AT_BRIDGE=1";
        envp0[25] = "GTK_A11Y=none";
        envp0[26] = "GTK_USE_PORTAL=0";
        envp0[27] = "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/dbus-absent";
        envp0[28] = "MOZ_DISABLE_A11Y=1";
        envp0[29] = "GSETTINGS_BACKEND=memory";
        envp0[30] = "GIO_USE_VFS=local";
        envp0[31] = "GVFS_DISABLE_FUSE=1";
        envp0[32] = "TMPDIR=/tmp";
        int en = 33;
        for (int k = 0; k < LX_ENV_CMDLINE && en < 44; k++)
            if (g_lx_env_cmdline[k]) envp0[en++] = g_lx_env_cmdline[k];
        for (int k = 0; k < LX_PEND_ENV; k++)
            if (g_pend_env_extra[k]) {
                if (en >= (int)(sizeof envp0 / sizeof envp0[0]) - 1) {
                    kprintf("[lx] envp0 FULL at %d: dropping '%s'\n", en, g_pend_env_extra[k]);
                    g_pend_env_extra[k] = 0;
                    continue;
                }
                kprintf("[lx] env[%d] = %s\n", en, g_pend_env_extra[k]);
                envp0[en++] = g_pend_env_extra[k]; g_pend_env_extra[k] = 0;
            }
        envp0[en] = 0;
        uint64_t interp_base = 0;
        if (g_pend_interp) {
            uint64_t ie = elf_load_at(g_pend_interp, g_pend_interp_sz, ELF_INTERP_BASE);
            if (!ie) goto fail_in_space;
            interp_base = ELF_INTERP_BASE;
            a->entry = ie;
            {
                const uint8_t *src = (const uint8_t *)g_pend_interp;
                int bad = 0;
                for (unsigned long off = 0x1000; off + 16 < g_pend_interp_sz && off < 0x30000; off += 0x1000) {
                    const uint8_t *dst = (const uint8_t *)(ELF_INTERP_BASE + off);
                    if (!vmm_translate((uint64_t)dst)) continue;
                    for (int q = 0; q < 16; q++) if (dst[q] != src[off + q]) { bad = 1; break; }
                    if (bad) {
                        kprintf("[linuxabi] INTERPRETER MISLOADED at +%lx: mapped %02x %02x %02x %02x, file %02x %02x %02x %02x\n",
                                off, dst[0], dst[1], dst[2], dst[3], src[off], src[off+1], src[off+2], src[off+3]);
                        break;
                    }
                }
            }
        }
        uint64_t rsp = lx_spawn_stack_dyn(elf, elf_image_bias(elf), prog_entry, interp_base,
                                          a->ustack, USTACK_BASE + PAGE_SIZE, argv0, envp0);
        if (!rsp) goto fail_in_space;
        a->ustack = rsp;
    }

    a->aslr_mmap_base = aslr_mmap_pick(); a->mmap_next = a->aslr_mmap_base;

    task_cr3_return(old);
    __asm__ volatile("push %0; popfq" : : "r"(flags) : "memory", "cc");

    a->task = task_create_stack(app_trampoline, a->cr3, a, 256 * 1024);
    if (!a->task) {
        vmm_destroy_address_space(a->cr3);
        a->used = 0;
        return 0;
    }

    pend_push(a);
    g_last_spawn_pid = a->pid;
    return a;

fail_in_space:
    task_cr3_return(old);
    __asm__ volatile("push %0; popfq" : : "r"(flags) : "memory", "cc");
    vmm_destroy_address_space(a->cr3);
    a->used = 0;
    return 0;
}

static void fork_child_trampoline(void) {
    task_finish_switch();
    struct app *a = cur();
    iret_to_user(&a->fork_frame);
}

static void thread_trampoline(void) {
    task_finish_switch();
    task_t *t = task_self();
    if (!t || !t->start_frame) {
        kprintf("[task] thread %d reached its trampoline with no start frame -- "
                "it was made runnable before its context was complete (M2014)\n",
                t ? t->id : -1);
        task_exit();
    }
    struct registers f = *t->start_frame;
    kfree(t->start_frame);
    t->start_frame = 0;
    iret_to_user(&f);
}

static int fd_pipe_idx(struct app *a, int fd, int want_write) {
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 1) return -1;
    if (a->fd[fd].write_end != (want_write ? 1 : 0)) return -1;
    return a->fd[fd].obj;
}

#define NMEMFD 256
#define MEMFD_MAX (16ul * 1024 * 1024)
#define MEMFD_WIN_BASE 0xFFFF903000000000ull
#define MEMFD_WIN(idx) (MEMFD_WIN_BASE + (uint64_t)(idx) * MEMFD_MAX)
unsigned long g_memfd_grown;
unsigned long g_memfd_reclaimed;
unsigned long g_memfd_leaked;

static struct memfd { int used, refs; unsigned seals; unsigned long size, cap;
                      char *buf; int mapped; char name[64];
                      int npg;
                      int drain;
                      volatile int glk;
                      int named; } memfds[NMEMFD];
static volatile int g_memfd_draining;

static void memfd_glk_take(struct memfd *m) {
    uint32_t spins = 0;
    while (__atomic_exchange_n(&m->glk, 1, __ATOMIC_ACQUIRE))
        if (++spins >= 1000) { spins = 0; task_yield(); }
}
static void memfd_glk_give(struct memfd *m) { __atomic_store_n(&m->glk, 0, __ATOMIC_RELEASE); }

static inline uint64_t memfd_lock_take(void);
static inline void memfd_lock_give(uint64_t f);
static int memfd_claim_nl(const char *name, int *live_out) {
    int got = -1, live = 0;
    for (int i = 0; i < NMEMFD; i++) if (!memfds[i].used && !memfds[i].drain) {
        struct memfd *m = &memfds[i];
        m->used = 1; m->refs = 1; m->seals = 0; m->size = 0; m->cap = 0;
        m->buf = 0; m->mapped = 0; m->npg = 0; m->named = 0;
        int j = 0; if (name) while (name[j] && j < (int)sizeof m->name - 1) { m->name[j] = name[j]; j++; }
        m->name[j] = 0;
        got = i;
        break;
    }
    if (got >= 0) for (int k = 0; k < NMEMFD; k++) if (memfds[k].used) live++;
    if (live_out) *live_out = live;
    return got;
}
static void memfd_claim_note(int got, int live, const char *name) {
    if (got < 0) {
        static int moaned;
        if (!moaned) { moaned = 1;
            kprintf("[memfd] TABLE FULL: all %d shared-memory objects are in use, "
                    "refusing to create '%s'. Something is not giving references back.\n",
                    NMEMFD, name ? name : "(anon)");
        }
        return;
    }
    static int peak;
    if (live > peak) {
        peak = live;
        kprintf("[memfd] %d of %d shared-memory objects live (new peak) -- '%s'\n",
                live, NMEMFD, name ? name : "(anon)");
    }
}
static void memfd_reclaim(void);
static int memfd_alloc(const char *name) {
    int live = 0;
    uint64_t f = memfd_lock_take();
    int got = memfd_claim_nl(name, &live);
    memfd_lock_give(f);
    if (got < 0 && __atomic_load_n(&g_memfd_draining, __ATOMIC_ACQUIRE)) {
        memfd_reclaim();
        f = memfd_lock_take();
        got = memfd_claim_nl(name, &live);
        memfd_lock_give(f);
    }
    memfd_claim_note(got, live, name);
    return got;
}
static volatile int g_memfd_lock;
static inline uint64_t memfd_lock_take(void) {
    uint64_t f; __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    while (__atomic_exchange_n(&g_memfd_lock, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    return f;
}
static inline void memfd_lock_give(uint64_t f) {
    __atomic_store_n(&g_memfd_lock, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
}
static void memfd_ref(int idx) {
    if (idx < 0 || idx >= NMEMFD) return;
    uint64_t f = memfd_lock_take();
    if (memfds[idx].used) memfds[idx].refs++;
    memfd_lock_give(f);
}

long app_memfd_size(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 3) return -1;
    int idx = a->fd[fd].obj;
    if (idx < 0 || idx >= NMEMFD || !memfds[idx].used) return -1;
    return (long)memfds[idx].size;
}
static void memfd_unref(int idx) {
    if (idx < 0 || idx >= NMEMFD) return;
    uint64_t f = memfd_lock_take();
    struct memfd *m = &memfds[idx];
    if (m->used && --m->refs <= 0) {
        m->used = 0; m->buf = 0; m->mapped = 0; m->size = m->cap = 0;
        if (m->npg) { m->drain = 1; __atomic_fetch_add(&g_memfd_draining, 1, __ATOMIC_ACQ_REL); }
    }
    memfd_lock_give(f);
}
#define MEMFD_RECLAIM_BATCH 128
static void memfd_reclaim(void) {
    if (!__atomic_load_n(&g_memfd_draining, __ATOMIC_ACQUIRE)) return;
    for (int idx = 0; idx < NMEMFD; idx++) {
        struct memfd *m = &memfds[idx];
        uint64_t f = memfd_lock_take();
        int mine = (m->drain == 1);
        if (mine) m->drain = 2;
        int npg = m->npg;
        memfd_lock_give(f);
        if (!mine) continue;
        uint64_t fr[MEMFD_RECLAIM_BATCH]; int nf = 0;
        for (int p = 0; p < npg || nf; ) {
            if (p < npg) {
                uint64_t va = MEMFD_WIN(idx) + (uint64_t)p * PAGE_SIZE;
                uint64_t ph = vmm_translate(va);
                p++;
                if (ph) { vmm_unmap(va); fr[nf++] = ph & ~(uint64_t)(PAGE_SIZE - 1); }
                if (nf < MEMFD_RECLAIM_BATCH && p < npg) continue;
            }
            if (!nf) break;
            if (vmm_tlb_shootdown()) {
                for (int k = 0; k < nf; k++) pmm_free_frame(fr[k]);
                __atomic_fetch_add(&g_memfd_reclaimed, (unsigned long)nf, __ATOMIC_RELAXED);
            } else {
                __atomic_fetch_add(&g_memfd_leaked, (unsigned long)nf, __ATOMIC_RELAXED);
                static int told;
                if (!told) { told = 1;
                    kprintf("[memfd] %d page(s) of a dead object KEPT rather than freed: the "
                            "shootdown was not acknowledged, so another core may still map them\n", nf); }
            }
            nf = 0;
        }
        f = memfd_lock_take();
        m->npg = 0; m->drain = 0;
        __atomic_fetch_sub(&g_memfd_draining, 1, __ATOMIC_ACQ_REL);
        memfd_lock_give(f);
    }
}
static void memfd_reclaimer(void) {
    for (;;) { memfd_reclaim(); task_sleep_ms(200); }
}
void app_memfd_start_reclaimer(void) { task_create(memfd_reclaimer, 0, 0); }

static int memfd_grow(struct memfd *m, unsigned long need) {
    if (need <= m->cap) return 0;
    if (need > MEMFD_MAX) return -1;
    int idx = (int)(m - memfds);
    int want = (int)((need + PAGE_SIZE - 1) / PAGE_SIZE);
    while (m->npg < want) {
        uint64_t ph = pmm_alloc_frame();
        if (!ph) return -1;
        memset(hhdm(ph), 0, PAGE_SIZE);
        if (vmm_map(MEMFD_WIN(idx) + (uint64_t)m->npg * PAGE_SIZE, ph, PTE_WRITABLE | PTE_NX) != 0) {
            pmm_free_frame(ph);
            return -1;
        }
        uint64_t f = memfd_lock_take();
        m->npg++;
        m->cap = (unsigned long)m->npg * PAGE_SIZE;
        m->buf = (char *)MEMFD_WIN(idx);
        memfd_lock_give(f);
        __atomic_fetch_add(&g_memfd_grown, 1, __ATOMIC_RELAXED);
    }
    return 0;
}

static int memfd_st_pass, memfd_st_fail;
static void memfd_ck(int cond, const char *what) {
    if (cond) { memfd_st_pass++; kprintf("[ ok ] memfd: %s\n", what); }
    else      { memfd_st_fail++; kprintf("[FAIL] memfd: %s\n", what); }
}
void app_memfd_selftest(void) {
    const unsigned long first = 2304, second = 6912;
    const char PAT = (char)0xA5;
    int idx = memfd_alloc("memfdselftest");
    if (idx < 0) { memfd_ck(0, "a memfd object was available"); goto summary; }
    struct memfd *m = &memfds[idx];
    memfd_glk_take(m);

    if (memfd_grow(m, first) != 0) { memfd_ck(0, "a fresh memfd grew to a cursor pool's size"); goto cleanup; }
    memfd_ck(1, "a fresh memfd grew to a cursor pool's size");
    m->size = first;
    for (unsigned long i = 0; i < first; i++) m->buf[i] = PAT;

    unsigned long cap0 = m->cap;
    char *old = m->buf;
    uint64_t ph0 = vmm_translate((uint64_t)(uintptr_t)old);
    memfd_ck(second > cap0, "the second resize really is past the capacity, so it must add pages");

    m->mapped = 1;
    int grew = memfd_grow(m, second);
    memfd_ck(grew == 0, "growing a MAPPED memfd past its capacity SUCCEEDS");
    if (grew != 0) goto cleanup;
    memfd_ck(m->cap >= second, "the capacity really did grow to hold the request");

    int intact = 1;
    for (unsigned long i = 0; i < first; i++) if (m->buf[i] != PAT) { intact = 0; break; }
    memfd_ck(intact, "the bytes written before the grow survived it");
    memfd_ck(m->buf == old, "the object did not move, so every pointer into it is still valid");
    memfd_ck(ph0 && vmm_translate((uint64_t)(uintptr_t)m->buf) == ph0,
             "its first page is still the same frame, so a live mapping still shares it");
    int zero = 1;
    for (unsigned long i = cap0; i < m->cap; i++) if (m->buf[i]) { zero = 0; break; }
    memfd_ck(zero, "the pages the grow added read as zeros");

    char *stable = m->buf;
    int again = memfd_grow(m, second + PAGE_SIZE);
    memfd_ck(again == 0 && m->buf == stable && m->cap >= second + PAGE_SIZE,
             "a further grow moves nothing either");

  cleanup:
    memfd_glk_give(m);
    m->mapped = 0;
    {   int npg = m->npg;
        memfd_unref(idx);
        memfd_ck(!memfds[idx].used && (npg == 0 || memfds[idx].drain == 1),
                 "a dead object's slot is held until its frames are reclaimed");
        memfd_reclaim();
        int gone = 1;
        for (int p = 0; p < npg; p++)
            if (vmm_translate(MEMFD_WIN(idx) + (uint64_t)p * PAGE_SIZE)) { gone = 0; break; }
        memfd_ck(gone && !memfds[idx].drain && !memfds[idx].npg,
                 "teardown unmapped and freed every page the object owned");
    }
  summary:
    kprintf("memfd self-test: %d passed, %d failed\n", memfd_st_pass, memfd_st_fail);
}

static unsigned long g_memfd_mmap_fail;
static uint64_t memfd_mmap_no(const char *why, int fd, uint64_t len, uint64_t off) {
    g_memfd_mmap_fail++;
    if (g_memfd_mmap_fail <= 8)
        kprintf("[memfd] mmap(fd %d, len %lx, off %lx) REFUSED: %s -- the caller gets ENOMEM and "
                "whatever it was going to share through this object does not get shared\n",
                fd, (unsigned long)len, (unsigned long)off, why);
    return 0;
}
unsigned long app_memfd_mmap_failures(void) { return g_memfd_mmap_fail; }

static uint64_t app_mmap_memfd_nl(int fd, uint64_t len, uint64_t off, int prot, int priv) {
    struct app *a = cur(); if (!a || !len) return 0;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 3)
        return memfd_mmap_no("that descriptor is not a memfd", fd, len, off);
    struct memfd *m = &memfds[a->fd[fd].obj];
    if (!m->used || !m->buf)
        return memfd_mmap_no("the object has no buffer", fd, len, off);
    len = (len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (off & (PAGE_SIZE - 1))
        return memfd_mmap_no("the offset is not page-aligned", fd, len, off);
    if (off + len > m->cap)
        return memfd_mmap_no("the range runs past the object's capacity", fd, len, off);
    if (vma_full(a))
        return memfd_mmap_no("the VMA table is full", fd, len, off);
    uint64_t base = 0;
    int vs11 = vma_reserve(a, len, 0, &base);
    if (vs11 < 0)
        return memfd_mmap_no(vma_full(a) ? "the VMA table is full"
                                         : "no free address range of that size", fd, len, off);
    a->vma[vs11].shared = priv ? 0 : 1;
    a->vma[vs11].foff = off;
    uint64_t pflags = PTE_USER | ((prot & 4) ? 0 : PTE_NX);
    if (prot & 2) pflags |= priv ? PTE_COW : PTE_WRITABLE;
    for (uint64_t i = 0; i < len; i += PAGE_SIZE) {
        uint64_t phys = vmm_translate((uint64_t)(uintptr_t)(m->buf + off + i));
        if (!phys || !pmm_refcountable(phys)) goto unwind;
        if (vmm_map(base + i, phys, pflags) != 0) goto unwind;
        pmm_addref(phys);
        continue;
      unwind:
        for (uint64_t u = 0; u < i; u += PAGE_SIZE) {
            uint64_t up = vmm_translate(base + u);
            if (up) { vmm_unmap(base + u); pmm_free_frame(up); }
        }
        vma_release(a, vs11);
        return memfd_mmap_no("a page of the object is unbacked or not refcountable, so the "
                             "mapping would have had a hole in it", fd, len, off);
    }
    m->mapped = 1;
    memfd_ref(a->fd[fd].obj);
    a->vma[vs11].mfd = (short)a->fd[fd].obj;
    a->vma[vs11].foff = off;
    a->vma[vs11].prot = (uint8_t)(VMA_PROT_READ | ((prot & 2) ? VMA_PROT_WRITE : 0) | ((prot & 4) ? VMA_PROT_EXEC : 0));

    return base;
}
static uint64_t app_mmap_drm_nl(int fd, uint64_t len, uint64_t off) {
    struct app *a = cur(); if (!a || !len) return 0;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 17) return 0;
    int node = a->fd[fd].obj;
    uint64_t have = drm_map_size(node, off);
    if (!have) return 0;
    len = (len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1);
    if (len > have) len = have;
    if (vma_full(a)) return 0;
    uint64_t base = 0;
    int vs = vma_reserve(a, len, 0, &base);
    if (vs < 0) return 0;
    a->vma[vs].shared = 1;
    uint64_t done = 0;
    for (uint64_t i = 0; i < len; i += PAGE_SIZE) {
        uint64_t phys = drm_map_frame_ref(node, off, i / PAGE_SIZE);
        if (!phys) break;
        if (vmm_map(base + i, phys, PTE_WRITABLE | PTE_USER | PTE_NX) != 0) { pmm_free_frame(phys); break; }
        done = i + PAGE_SIZE;
    }
    if (done != len) {
        for (uint64_t i = 0; i < done; i += PAGE_SIZE) {
            uint64_t phys = vmm_translate(base + i);
            vmm_unmap(base + i);
            if (phys) pmm_free_frame(phys & ~(uint64_t)(PAGE_SIZE - 1));
        }
        vma_release(a, vs);
        return 0;
    }
    a->vma[vs].mfd = -1;
    a->vma[vs].foff = off;
    a->vma[vs].prot = VMA_PROT_READ | VMA_PROT_WRITE;
    return base;
}

uint64_t app_mmap_drm(int fd, uint64_t len, uint64_t off) {
    struct app *a_ = cur();
    uint64_t f_ = vma_lock(a_);
    uint64_t r_ = app_mmap_drm_nl(fd, len, off);
    vma_unlock(a_, f_);
    return r_;
}

uint64_t app_mmap_memfd(int fd, uint64_t len, uint64_t off) { return app_mmap_memfd_ex(fd, len, off, 3, 0); }
uint64_t app_mmap_memfd_ex(int fd, uint64_t len, uint64_t off, int prot, int priv) {
    struct app *a_ = cur();
    if (a_ && fd >= 0 && fd < APP_NFD && a_->fd[fd].used && a_->fd[fd].type == 3 && len &&
        !(off & (PAGE_SIZE - 1)) && off + len <= MEMFD_MAX) {
        struct memfd *m = &memfds[a_->fd[fd].obj];
        memfd_glk_take(m);
        if (m->used && m->buf) (void)memfd_grow(m, off + ((len + PAGE_SIZE - 1) & ~(uint64_t)(PAGE_SIZE - 1)));
        memfd_glk_give(m);
    }
    uint64_t f_ = vma_lock(a_);
    uint64_t r_ = app_mmap_memfd_nl(fd, len, off, prot, priv);
    vma_unlock(a_, f_);
    return r_;
}

int app_scm_take_memfd_idx(int ep, void **base, unsigned long *size, int *idx_out) {
    static int told;
    struct scmq *q = scm_in(ep);
    if (!q) {
        if (told++ < 8)
            kprintf("[scm] ep %d (conn %d) has NO QUEUE: the connection index is past "
                    "SCM_SLOTS (%d) -- this connection can never pass a descriptor\n",
                    ep, unix_ep_conn(ep), SCM_SLOTS);
        return -1;
    }
    if (scmq_empty(q)) {
        if (told++ < 8)
            kprintf("[scm] ep %d (conn %d) queue is EMPTY -- the sender either never "
                    "queued one or an earlier take consumed it\n", ep, unix_ep_conn(ep));
        return -1;
    }
    if (g_scmpool[q->head].fe.type != 3) {
        if (told++ < 8)
            kprintf("[scm] ep %d queue head is fd type %d, not a memfd\n",
                    ep, g_scmpool[q->head].fe.type);
        return -1;
    }
    int idx = g_scmpool[q->head].fe.obj;
    if (idx < 0 || idx >= NMEMFD || !memfds[idx].used || !memfds[idx].buf) {
        if (told++ < 8)
            kprintf("[scm] ep %d queue head names memfd %d, which is %s\n", ep, idx,
                    (idx < 0 || idx >= NMEMFD) ? "out of range"
                      : !memfds[idx].used ? "not in use" : "in use but has no buffer");
        return -1;
    }
    if (base) *base = memfds[idx].buf;
    if (size) *size = memfds[idx].size ? memfds[idx].size : memfds[idx].cap;
    if (idx_out) *idx_out = idx;
    memfd_ref(idx);
    memfd_unref(idx);
    {   uint64_t sfl = scm_lock_take();
        short e = q->head;
        if (e >= 0) {
            q->head = g_scmpool[e].next;
            if (q->head < 0) q->tail = -1;
            g_scmpool[e].next = g_scmfree; g_scmfree = e;
        }
        scm_lock_give(sfl);
    }
    return 0;
}
int app_scm_take_memfd(int ep, void **base, unsigned long *size) {
    return app_scm_take_memfd_idx(ep, base, size, 0);
}

unsigned long g_memfd_share_bad, g_memfd_share_ok;
extern unsigned long g_flt_cow_shared;
unsigned long app_memfd_share_audit(int verbose) {
    unsigned long bad = 0, okc = 0, maps = 0;
    for (int mi = 0; mi < NMEMFD; mi++) {
        struct memfd *m = &memfds[mi];
        if (!m->used || !m->buf || !m->mapped) continue;
        for (int pi = 0; pi < MAX_APPS; pi++) {
            struct app *a = &apps[pi];
            if (!a->used || !a->cr3) continue;
            for (int i = 0; i < a->nvma; i++) {
                uint64_t vstart = 0, vlen = 0, vfoff = 0;
                uint64_t fl = vma_lock(a);
                if (a->vma[i].len && a->vma[i].mfd == mi && a->vma[i].shared) {
                    vstart = a->vma[i].start; vlen = a->vma[i].len; vfoff = a->vma[i].foff;
                }
                vma_unlock(a, fl);
                if (!vlen) continue;
                maps++;
                uint64_t npg = vlen / PAGE_SIZE;
                if (!npg) continue;
                uint64_t stride = npg > 16 ? npg / 16 : 1;
                for (uint64_t pg = 0; pg < npg; pg += stride) {
                    uint64_t off = pg * PAGE_SIZE;
                    uint64_t ooff = vfoff + off;
                    if (ooff >= m->cap) break;
                    uint64_t want = vmm_translate((uint64_t)(uintptr_t)(m->buf + ooff));
                    uint64_t got  = vmm_translate_in(a->cr3, vstart + off);
                    if (!want) continue;
                    if (got == want) { okc++; continue; }
                    bad++;
                    if (bad <= 4)
                        kprintf("[share] ** memfd %d ('%s') is NOT SHARED with pid %d: object offset "
                                "%lu is phys %lx, but the process's mapping at %lx resolves to %lx "
                                "-- %s **\n",
                                mi, m->name[0] ? m->name : "?", a->pid, (unsigned long)ooff,
                                (unsigned long)want, (unsigned long)(vstart + off),
                                (unsigned long)got,
                                got ? "a DIFFERENT frame, so whatever that process writes there "
                                      "nobody else sees"
                                    : "NOT MAPPED AT ALL, though a memfd mapping is eager: "
                                      "something unmapped it and left the VMA behind");
                }
            }
        }
    }
    g_memfd_share_bad += bad;
    g_memfd_share_ok  += okc;
    if (verbose)
        kprintf("[share] %lu mapping(s) of mapped memfds, %lu sampled page(s) agree, %lu do NOT "
                "(sampled 16 per mapping, so the pages between are not proven); %lu COW fault(s) "
                "on a shared page were answered WITHOUT copying (M2209)\n",
                maps, okc, bad, g_flt_cow_shared);
    if (verbose) {
        int listed = 0;
        for (int mi = 0; mi < NMEMFD && listed < 12; mi++) {
            struct memfd *m = &memfds[mi];
            if (!m->used || !m->buf) continue;
            const char *n = m->name;
            if (!(n[0]=='o' && n[1]=='r' && n[2]=='g' && n[3]=='.')) continue;
            int pids[8], np2 = 0;
            for (int pi = 0; pi < MAX_APPS && np2 < 8; pi++) {
                struct app *a2 = &apps[pi];
                if (!a2->used || !a2->cr3) continue;
                int has = 0;
                uint64_t fl2 = vma_lock(a2);
                for (int i = 0; i < a2->nvma; i++)
                    if (a2->vma[i].len && a2->vma[i].mfd == mi) { has = 1; break; }
                vma_unlock(a2, fl2);
                if (has) pids[np2++] = a2->pid;
            }
            listed++;
            if (np2 == 0)
                kprintf("[share]   '%s' (%lu bytes) is mapped by NOBODY -- whoever created it "
                        "has not mmap'd it and no peer has either\n", n, m->size);
            else {
                kprintf("[share]   '%s' (%lu bytes) mapped by %d process(es):", n, m->size, np2);
                for (int i = 0; i < np2; i++) kprintf(" pid %d", pids[i]);
                kprintf("%s\n", np2 == 1 ? "  -- ONE side only, so nothing is being shared "
                                            "through it" : "");
            }
        }
    }
    return bad;
}

int app_memfd_obj_info(int idx, void **base, unsigned long *size, unsigned long *cap) {
    if (idx < 0 || idx >= NMEMFD) return -1;
    uint64_t f = memfd_lock_take();
    int ok = memfds[idx].used && memfds[idx].buf;
    if (ok) {
        if (base) *base = memfds[idx].buf;
        if (size) *size = memfds[idx].size;
        if (cap)  *cap  = memfds[idx].cap;
    }
    memfd_lock_give(f);
    return ok ? 0 : -1;
}

void app_memfd_obj_ref(int idx)   { memfd_ref(idx); }
void app_memfd_obj_unref(int idx) { memfd_unref(idx); }
int app_memfd_inuse(void) {
    int n = 0;
    uint64_t f = memfd_lock_take();
    for (int i = 0; i < NMEMFD; i++) if (memfds[i].used) n++;
    memfd_lock_give(f);
    return n;
}

int app_scm_give_kernel_memfd(int ep, const char *name, const void *data, unsigned long len) {
    struct scmq *q = scm_out(ep); if (!q) return -1;
    if (app_scm_capacity() < 1) return -1;
    int idx = memfd_alloc(name); if (idx < 0) return -1;
    struct memfd *m = &memfds[idx];
    memfd_glk_take(m);
    int grew = memfd_grow(m, len);
    memfd_glk_give(m);
    if (grew != 0) { memfd_unref(idx); return -1; }
    for (unsigned long i = 0; i < len; i++) m->buf[i] = ((const char *)data)[i];
    m->size = len;
    struct fdent fe;
    for (unsigned long i = 0; i < sizeof fe; i++) ((char *)&fe)[i] = 0;
    fe.used = 1; fe.type = 3 ; fe.obj = idx; fe.off = 0;
    {   uint64_t sfl = scm_lock_take();
        scm_pool_init();
        short e = g_scmfree;
        if (e < 0) { scm_lock_give(sfl); memfd_unref(idx); return -1; }
        g_scmfree = g_scmpool[e].next;
        g_scmpool[e].next = -1;
        g_scmpool[e].fe = fe;
        if (q->tail < 0) { q->head = q->tail = e; }
        else { g_scmpool[q->tail].next = e; q->tail = e; }
        scm_lock_give(sfl);
    }
    return 0;
}

#define APP_FD_FIRST 3
static int app_fd_over_limit(struct app *a) {
    if (!a->rlim_nofile) return 0;
    int used = 0;
    for (int i = APP_FD_FIRST; i < APP_NFD; i++) if (a->fd[i].used) used++;
    return used >= (int)a->rlim_nofile;
}

static volatile int fdt_lock;
static void fdt_take(void) {
    uint32_t spins = 0;
    while (__atomic_exchange_n(&fdt_lock, 1, __ATOMIC_ACQUIRE))
        if (++spins >= 1000) { spins = 0; task_yield(); }
}
static void fdt_give(void) { __atomic_store_n(&fdt_lock, 0, __ATOMIC_RELEASE); }

static void *g_fd_owner[APP_NFD];

static uint8_t g_fd_claimed[MAX_APPS][APP_NFD];
static int app_slot(struct app *a) {
    long i = a - apps;
    return (i >= 0 && i < MAX_APPS) ? (int)i : -1;
}
static void app_fd_claims_reset(struct app *a) {
    int ai = app_slot(a);
    if (ai < 0) return;
    for (int i = 0; i < APP_NFD; i++) g_fd_claimed[ai][i] = 0;
}
static void app_fd_mark(struct app *a, int fd, int v) {
    int ai = app_slot(a);
    if (ai >= 0 && fd >= 0 && fd < APP_NFD) g_fd_claimed[ai][fd] = (uint8_t)v;
}
void app_fd_unclaim_mark(struct app *a, int fd) {
    if (fd >= 0 && fd < APP_NFD && g_fd_owner[fd] == (void *)a) g_fd_owner[fd] = 0;
}
static int app_fd_claim(struct app *a) {
    if (!a) return -1;
    fdt_take();
    int fd = -1;
    {   int ai = app_slot(a);
        if (!app_fd_over_limit(a))
            for (int i = APP_FD_FIRST; i < APP_NFD; i++)
                if (!a->fd[i].used && !(ai >= 0 && g_fd_claimed[ai][i])) { fd = i; break; }
        if (fd < 0) {
            static int shown;
            if (++shown <= 4) {
                int nused = 0, nclaim = 0, nboth = 0;
                for (int i = APP_FD_FIRST; i < APP_NFD; i++) {
                    int u = a->fd[i].used ? 1 : 0;
                    int c = (ai >= 0 && g_fd_claimed[ai][i]) ? 1 : 0;
                    nused += u; nclaim += c; nboth += (u && c);
                }
                kprintf("[fd] pid %d OUT OF DESCRIPTORS: %d held, %d claimed, %d both -- "
                        "%d slot(s) blocked by a CLAIM WITH NO OWNER%s\n",
                        app_current_pid(), nused, nclaim, nboth, nclaim - nboth,
                        app_fd_over_limit(a) ? " (RLIMIT_NOFILE reached)" : "");
                {   int byt[20]; for (int k = 0; k < 20; k++) byt[k] = 0;
                    for (int i = APP_FD_FIRST; i < APP_NFD; i++)
                        if (a->fd[i].used) {
                            int t = a->fd[i].type; if (t < 0 || t > 19) t = 19;
                            byt[t]++;
                        }
                    static const char *tn[20] = { "free","pipe","file","memfd","timerfd",
                        "eventfd","epoll","pidfd","inotify","udp","tcp","pty","unix",
                        "unix-listen","console","inet-listen","inet-accepted","?17","?18","other" };
                    kprintf("[fd]   by type:");
                    for (int k = 0; k < 20; k++) if (byt[k]) kprintf(" %s=%d", tn[k], byt[k]);
                    kprintf("\n");
                }
            }
        }
    }
    if (fd >= 0) {
        { void **owner = g_fd_owner;
          if (owner[fd] == (void *)a) {
              static int shown;
              if (++shown <= 8)
                  kprintf("[fdrace] ** fd %d handed to tid %d while pid %d STILL HOLDS IT -- "
                          "two owners, one descriptor **\n", fd,
                          task_self() ? (int)task_self()->id : -1, app_current_pid());
          }
          owner[fd] = (void *)a; }
        app_fd_mark(a, fd, 1);
        a->fd[fd] = (struct fdent){ 0 };
        a->fd[fd].used = 1;
    }
    fdt_give();
    return fd;
}
static void app_fd_unclaim(struct app *a, int fd) {
    if (!a || fd < 0 || fd >= APP_NFD) return;
    fdt_take();
    a->fd[fd] = (struct fdent){ 0 };
    app_fd_mark(a, fd, 0);
    fdt_give();
}

int app_pipe(int *out) {
    struct app *a = cur(); if (!a) return -1;
    int idx = pipe_new(); if (idx < 0) return -1;
    int rfd = -1, wfd = -1;
    int nofile_used = 0;
    for (int i = APP_FD_FIRST; i < APP_NFD; i++) if (a->fd[i].used) nofile_used++;
    if (!a->rlim_nofile || nofile_used + 2 <= (int)a->rlim_nofile) {
        rfd = app_fd_claim(a);
        wfd = app_fd_claim(a);
    }
    if (rfd < 0 || wfd < 0) {
        app_fd_unclaim(a, rfd); app_fd_unclaim(a, wfd);
        pipe_close_end(idx, 0); pipe_close_end(idx, 1); return -1;
    }
    a->fd[rfd] = (struct fdent){ 1, 1, 0, idx, {0}, 0 };
    a->fd[wfd] = (struct fdent){ 1, 1, 1, idx, {0}, 0 };
    out[0] = rfd; out[1] = wfd; return 0;
}
int app_pipe2(int *out, int flags) {
    if (app_pipe(out) < 0) return -1;
    if (flags & O_CLOEXEC) { struct app *a = cur(); if (a) { a->fd[out[0]].cloexec = 1; a->fd[out[1]].cloexec = 1; } }
    return 0;
}
#define FILEFD_CAP (1u << 20)
#define EVFD_NWAIT 16
static struct { struct app *a; int fd; void *task; int used; } g_evfd_wait[EVFD_NWAIT];
static void eof_spin_watch(struct app *a, int fd, long n) {
    static int lastfd = -1; static unsigned long run; static int told;
    if (n != 0) { if (fd == lastfd) run = 0; return; }
    if (fd != lastfd) { lastfd = fd; run = 0; }
    if (++run == 200 && !told) {
        told = 1;
        kprintf("[nettrace] pid %d fd %d (type %d) has read EOF 200 times in a row -- "
                "this thread is spinning on a descriptor that will never have data\n",
                a->pid, fd, a->fd[fd].used ? a->fd[fd].type : -1);
        if (a->fd[fd].used && a->fd[fd].type == 2)
            kprintf("[nettrace]   it is the file '%s' at offset %ld\n",
                    a->fd[fd].path, file_off(a, fd));
    }
}
#define NET_BLOCKING(expr) ({                                             \
    uint64_t _nf; __asm__ volatile("pushfq; pop %0" : "=r"(_nf));          \
    __asm__ volatile("sti");                                               \
    __typeof__(expr) _nr = (expr);                                         \
    if (!(_nf & (1u << 9))) __asm__ volatile("cli");                       \
    _nr; })

static long app_fd_read_inner(int fd, void *buf, unsigned long max);
static void epoll_note_drain(struct app *a, int fd);
static void epoll_note_post(struct app *a, int fd);
static void epoll_note_peer_ready(int fdtype, int obj);
void app_wake_pollers(struct app *a);
long app_fd_read(int fd, void *buf, unsigned long max) {
    long n = app_fd_read_inner(fd, buf, max);
    if (g_net_trace) { struct app *a = cur(); if (a) eof_spin_watch(a, fd, n); }
    if (n > 0) { struct app *a = cur(); if (a) epoll_note_drain(a, fd); }
    return n;
}
#define APP_NOFD 1024
static struct { int refs; long off; uint8_t append; } g_ofd[APP_NOFD];
static volatile int g_ofd_lk;
static int ofd_new(long off, int append) {
    uint64_t f;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    while (__atomic_exchange_n(&g_ofd_lk, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    int h = 0;
    for (int i = 0; i < APP_NOFD; i++)
        if (!g_ofd[i].refs) { g_ofd[i].refs = 1; g_ofd[i].off = off; g_ofd[i].append = (uint8_t)append; h = i + 1; break; }
    __atomic_store_n(&g_ofd_lk, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
    return h;
}
static void ofd_ref(int h)   { if (h > 0 && h <= APP_NOFD) __atomic_fetch_add(&g_ofd[h - 1].refs, 1, __ATOMIC_ACQ_REL); }
static void ofd_unref(int h) { if (h > 0 && h <= APP_NOFD && g_ofd[h - 1].refs > 0) __atomic_fetch_sub(&g_ofd[h - 1].refs, 1, __ATOMIC_ACQ_REL); }
static long file_off(struct app *a, int fd) {
    int h = a->fd[fd].obj;
    return (h > 0 && h <= APP_NOFD) ? g_ofd[h - 1].off : a->fd[fd].off;
}
static void file_off_set(struct app *a, int fd, long v) {
    int h = a->fd[fd].obj;
    if (h > 0 && h <= APP_NOFD) g_ofd[h - 1].off = v; else a->fd[fd].off = v;
}
static int file_append(struct app *a, int fd) {
    int h = a->fd[fd].obj;
    return (h > 0 && h <= APP_NOFD) ? g_ofd[h - 1].append : 0;
}

static long app_fd_read_inner(int fd, void *buf, unsigned long max) {
    struct app *a = cur(); if (!a) return -1;
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 2) {
        long off = file_off(a, fd);
        if (off < 0) return -1;
        { struct statx st;
          if (vfs_stat(a->fd[fd].path, &st) == 0 && (st.stx_mode & S_IFMT) == S_IFDIR)
              return APP_FD_EISDIR; }
        long n = vfs_pread(a->fd[fd].path, buf, max, (uint64_t)off);
        if (n > 0) file_off_set(a, fd, off + n);
        if (n < 0) {
            static int told;
            if (++told <= 12)
                kprintf("[app] read(fd %d) FAILED on an open regular file: \"%s\" off=%ld max=%lu\n",
                        fd, a->fd[fd].path, off, max);
        }
        return n;
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 3) {
        struct memfd *m = &memfds[a->fd[fd].obj];
        long off = a->fd[fd].off; if (off < 0) return -1;
        if ((unsigned long)off >= m->size) return 0;
        unsigned long n = m->size - (unsigned long)off; if (n > max) n = max;
        for (unsigned long i = 0; i < n; i++) ((char *)buf)[i] = m->buf[off + i];
        a->fd[fd].off = off + (long)n;
        return (long)n;
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 4) {
        if (max < 8) return -1;
        for (;;) {
            uint64_t f = irq_save();
            long exp = a->fd[fd].off;
            uint64_t now = timer_ms();
            if (exp != 0 && now >= (uint64_t)exp) {
                long interval = a->fd[fd].obj;
                uint64_t count = 1;
                if (interval > 0) {
                    count += (now - (uint64_t)exp) / (uint64_t)interval;
                    a->fd[fd].off = exp + (long)(count * (uint64_t)interval);
                } else {
                    a->fd[fd].off = 0;
                }
                irq_restore(f);
                for (int i = 0; i < 8; i++) ((char *)buf)[i] = (char)(count >> (i * 8));
                return 8;
            }
            irq_restore(f);
            if (app_fd_nonblock(fd)) return APP_FD_EAGAIN;
            if (a->kill || a->exited) return -1;
            uint64_t wait = exp ? (uint64_t)exp - now : 10;
            if (wait > 10) wait = 10;
            task_sleep_ms(wait ? (int)wait : 1);
            if (!a->fd[fd].used || a->fd[fd].type != 4) return -1;
        }
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 5) {
        if (max < 8) return -1;
        for (;;) {
            uint64_t f = irq_save();
            if (a->fd[fd].off > 0) {
                long cnt = a->fd[fd].off;
                uint64_t val = a->fd[fd].write_end ? 1u : (uint64_t)cnt;
                a->fd[fd].off = a->fd[fd].write_end ? cnt - 1 : 0;
                irq_restore(f);
                for (int i = 0; i < 8; i++) ((char *)buf)[i] = (char)(val >> (i * 8));
                return 8;
            }
            if (a->fd[fd].obj || app_fd_nonblock(fd)) { irq_restore(f); return APP_FD_EAGAIN; }
            int slot = -1;
            for (int i = 0; i < EVFD_NWAIT; i++) if (!g_evfd_wait[i].used) { slot = i; break; }
            if (slot < 0) { irq_restore(f); return -1; }
            g_evfd_wait[slot].a = a; g_evfd_wait[slot].fd = fd; g_evfd_wait[slot].task = task_self(); g_evfd_wait[slot].used = 1;
            irq_restore(f);
            task_block();
            g_evfd_wait[slot].used = 0;
            if (a->kill || a->exited) return -1;
        }
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 8) {
        for (;;) {
            long n = inotify_read(a->fd[fd].obj, buf, max);
            if (n != 0) return n;
            if (app_fd_nonblock(fd)) return APP_FD_EAGAIN;
            if (a->kill || a->exited) return 0;
            task_sleep_ms(10);
            if (!a->fd[fd].used || a->fd[fd].type != 8) return -1;
        }
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 16) {
        long n = NET_BLOCKING(net_tcp_accept_recv((uint8_t *)buf, (int)max, app_fd_nonblock(fd) ? 0 : 20));
        if (n < 0) return 0;
        if (n == 0 && app_fd_nonblock(fd)) return APP_FD_EAGAIN;
        return n;
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 14) {
        struct app *src = a->out_to ? a->out_to : a;
        if (!max) return 0;
        if (!a->out_to && !src->cols) return 0;
        if (a->keyseq_i < a->keyseq_n) {
            unsigned long k = 0;
            while (k < max && a->keyseq_i < a->keyseq_n) ((char *)buf)[k++] = a->keyseq[a->keyseq_i++];
            if (a->keyseq_i >= a->keyseq_n) a->keyseq_i = a->keyseq_n = 0;
            return (long)k;
        }
        for (;;) {
            int c = iq_get(src);
            if (c >= 0) {
                const char *seq = 0;
                switch (c) {
                case 0x11: seq = "\x1b[A"; break;
                case 0x12: seq = "\x1b[B"; break;
                case 0x13: seq = "\x1b[D"; break;
                case 0x14: seq = "\x1b[C"; break;
                case 0x15: seq = "\x1b[5~"; break;
                case 0x16: seq = "\x1b[6~"; break;
                default: break;
                }
                if (seq) {
                    a->keyseq_n = 0;
                    for (int q = 0; seq[q] && q < (int)sizeof a->keyseq; q++)
                        a->keyseq[a->keyseq_n++] = seq[q];
                    a->keyseq_i = 0;
                    unsigned long k = 0;
                    while (k < max && a->keyseq_i < a->keyseq_n) ((char *)buf)[k++] = a->keyseq[a->keyseq_i++];
                    if (a->keyseq_i >= a->keyseq_n) a->keyseq_i = a->keyseq_n = 0;
                    return (long)k;
                }
                if (c == '\n' && tio_wants_cr(a)) c = '\r';
                { extern int g_lx_keytrace; static int shown;
                  if (g_lx_keytrace && shown < 64) {
                      shown++;
                      kprintf("[keys] pid %d reads 0x%02x%s\n", a->pid, (unsigned char)c,
                              (c == '\r') ? " (CR)" : (c == '\n') ? " (LF)" : ""); } }
                ((char *)buf)[0] = (char)c;
                if ((a->tio_valid ? (a->tio_lflag & TIO_ECHO) : 1) && !a->out_to) {
                    char e = (char)((c == '\r') ? '\n' : c);
                    if ((unsigned char)e >= 0x20 || e == '\n' || e == '\t') grid_write(a, &e, 1);
                }
                return 1;
            }
            if (app_fd_nonblock(fd)) return APP_FD_EAGAIN;
            if (a->kill) return 0;
            task_sleep_ms(10);
        }
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 9) {
        if (!a->fd[fd].peer_port) return -1;
        return app_recvfrom(fd, buf, (int)max, 0, 0);
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 10) {
        net_tcp_sock_set_nonblock(a->fd[fd].obj, a->fd[fd].nonblock);
        long n = NET_BLOCKING(net_tcp_sock_recv(a->fd[fd].obj, buf, max));
        g_net_calls++;
        if (g_net_trace)
            kprintf("[nettrace] t=%lums pid %d fd %d recv(%lu) -> %ld%s\n",
                    (unsigned long)timer_ms(), a->pid, fd, max, n,
                    (n == NET_SOCK_EAGAIN) ? " (EAGAIN)" : "");
        return (n == NET_SOCK_EAGAIN) ? APP_FD_EAGAIN : n;
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 11) {
        if (app_fd_nonblock(fd) && !pty_ready(a->fd[fd].obj)) return APP_FD_EAGAIN;
        return pty_read(a->fd[fd].obj, buf, max);
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 12) {
        if (a->fd[fd].obj < 0) return -1;
        if (app_fd_nonblock(fd) && !unix_readable(a->fd[fd].obj)) return APP_FD_EAGAIN;
        return unix_recv(a->fd[fd].obj, buf, max);
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 13) return -1;
    int idx = fd_pipe_idx(a, fd, 0); if (idx < 0) return -1;
    if (app_fd_nonblock(fd) && !pipe_readable(idx)) return APP_FD_EAGAIN;
    return pipe_read(idx, buf, max);
}
static long app_file_write_at(struct app *a, int fd, const void *buf, unsigned long len, long off) {
    if (!a->fd[fd].write_end) return -1;
    if (off < 0) return -1;
    if (a->rlim_fsize && (unsigned long)off + len > a->rlim_fsize) {
        app_request_signal(a, SIGXFSZ);
        return -1;
    }

    long pw = vfs_pwrite(a->fd[fd].path, buf, len, (uint64_t)off);
    if (pw != VFS_PWRITE_UNSUPPORTED) return pw;

    if ((unsigned long)off + len > FILEFD_CAP) return -1;
    struct statx st; long sz = (vfs_stat(a->fd[fd].path, &st) == 0) ? (long)st.stx_size : 0;
    unsigned long need = (unsigned long)off + len;
    if ((unsigned long)sz > need) need = (unsigned long)sz;
    char *tmp = kmalloc(need ? need : 1); if (!tmp) return -1;
    long got = vfs_read(a->fd[fd].path, tmp, need);
    if (got < 0) got = 0;
    for (long i = got; i < off; i++) tmp[i] = 0;
    for (unsigned long i = 0; i < len; i++) tmp[off + i] = ((const char *)buf)[i];
    long w = vfs_write(a->fd[fd].path, tmp, need);
    kfree(tmp);
    if (w < 0) return -1;
    return (long)len;
}
#define SIGPIPE 13
static long app_fd_write_inner(int fd, const void *buf, unsigned long len);
long app_fd_write(int fd, const void *buf, unsigned long len) {
    long n = app_fd_write_inner(fd, buf, len);
    if (n > 0) { struct app *a = cur(); if (a) epoll_note_drain(a, fd); }
    return n;
}
static long app_fd_write_inner(int fd, const void *buf, unsigned long len) {
    struct app *a = cur(); if (!a) return -1;
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 2) {
        long off = file_off(a, fd);
        if (file_append(a, fd)) {
            struct statx st;
            if (vfs_stat(a->fd[fd].path, &st) == 0) off = (long)st.stx_size;
        }
        long n = app_file_write_at(a, fd, buf, len, off);
        if (n > 0) file_off_set(a, fd, off + n);
        return n;
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 3) {
        struct memfd *m = &memfds[a->fd[fd].obj];
        if (m->seals & F_SEAL_WRITE) return -1;
        long off = a->fd[fd].off; if (off < 0) return -1;
        unsigned long end = (unsigned long)off + len;
        if (end < (unsigned long)off) return -1;
        if (end > m->size) {
            if (m->seals & F_SEAL_GROW) return -1;
            memfd_glk_take(m);
            if (end > m->size) {
                if (memfd_grow(m, end) != 0) { memfd_glk_give(m); return -1; }
                for (unsigned long i = m->size; i < (unsigned long)off; i++) m->buf[i] = 0;
                m->size = end;
            }
            memfd_glk_give(m);
        }
        if (end > m->cap) return -1;
        for (unsigned long i = 0; i < len; i++) m->buf[off + i] = ((const char *)buf)[i];
        a->fd[fd].off = off + (long)len;
        return (long)len;
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 5) {
        if (len < 8) return -1;
        uint64_t add = 0;
        for (int i = 0; i < 8; i++) add |= (uint64_t)(unsigned char)((const char *)buf)[i] << (i * 8);
        if (add == 0xFFFFFFFFFFFFFFFFull) return -1;
        uint64_t f = irq_save();
        long nc = a->fd[fd].off + (long)add;
        if (nc < a->fd[fd].off) { irq_restore(f); return -1; }
        a->fd[fd].off = nc;
        for (int i = 0; i < EVFD_NWAIT; i++)
            if (g_evfd_wait[i].used && g_evfd_wait[i].a == a && g_evfd_wait[i].fd == fd) {
                g_evfd_wait[i].used = 0;
                task_wake((task_t *)g_evfd_wait[i].task);
            }
        irq_restore(f);
        epoll_note_post(a, fd);
        app_wake_pollers(a);
        return 8;
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 16) {
        int w = NET_BLOCKING(net_tcp_accept_send((const uint8_t *)buf, (int)len));
        return (w < 0) ? APP_FD_EPIPE : (long)len;
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 14) {
        if (a->out_to) { app_write_to((app_t *)a->out_to, (const char *)buf, (unsigned)len); return (long)len; }
        console_write_n((const char *)buf, len);
        return (long)len;
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 9) {
        if (!a->fd[fd].peer_port) return -1;
        return app_sendto(fd, a->fd[fd].peer_ip, a->fd[fd].peer_port, buf, (int)len);
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 10) {
        long w = NET_BLOCKING(net_tcp_sock_send(a->fd[fd].obj, buf, (int)len));
        g_net_calls++;
        if (g_net_trace)
            kprintf("[nettrace] t=%lums pid %d fd %d send(%u) -> %ld\n",
                    (unsigned long)timer_ms(), a->pid, fd, len, w);
        return w;
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 11) {
        long ptw = pty_write(a->fd[fd].obj, buf, len);
        if (ptw > 0) epoll_note_peer_ready(11, a->fd[fd].obj ^ 1);
        return ptw;
    }
    if (fd >= 0 && fd < APP_NFD && a->fd[fd].used && a->fd[fd].type == 12) {
        if (a->fd[fd].obj < 0) return -1;
        long w = unix_send_ex(a->fd[fd].obj, buf, len, app_fd_nonblock(fd));
        if (w > 0) epoll_note_peer_ready(12, a->fd[fd].obj ^ 1);
        if (w == UNIX_EAGAIN) return APP_FD_EAGAIN;
        if (w < 0) { app_request_signal(a, SIGPIPE); return APP_FD_EPIPE; }
        return w;
    }
    int idx = fd_pipe_idx(a, fd, 1); if (idx < 0) return -1;
    long pw = pipe_write_ex(idx, buf, len, app_fd_nonblock(fd));
    if (pw > 0) app_wake_pollers(a);
    if (pw == PIPE_EAGAIN) return APP_FD_EAGAIN;
    if (pw == -1) app_request_signal(a, SIGPIPE);
    return pw;
}
long app_pread(int fd, void *buf, unsigned long max, long off) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 2 || off < 0) return -1;
    return vfs_pread(a->fd[fd].path, buf, max, (uint64_t)off);
}
long app_pwrite(int fd, const void *buf, unsigned long len, long off) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 2) return -1;
    return app_file_write_at(a, fd, buf, len, off);
}
static void epoll_ref(int idx);
static void epoll_unref(int idx);
static void epoll_forget_fd(struct app *a, int fd);
int app_fd_nonblock(int fd) {
    struct app *a = cur(); if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return 0;
    return a->fd[fd].nonblock ? 1 : 0;
}
int app_fd_set_nonblock(int fd, int on) {
    struct app *a = cur(); if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    a->fd[fd].nonblock = on ? 1 : 0;
    return 0;
}
int app_fd_set_cloexec(int fd, int on) {
    struct app *a = cur(); if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    a->fd[fd].cloexec = on ? 1 : 0;
    return 0;
}
int app_current_pid(void) { struct app *a = cur(); return a ? a->pid : -1; }

int app_fd_obj(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    return a->fd[fd].obj;
}

int app_fd_type(int fd) {
    struct app *a = cur(); if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    return a->fd[fd].type;
}

int app_fd_close(int fd) {
    struct app *a = cur(); if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    epoll_forget_fd(a, fd);
    if (a->fd[fd].type == 1) pipe_close_end(a->fd[fd].obj, a->fd[fd].write_end);
    else if (a->fd[fd].type == 3) memfd_unref(a->fd[fd].obj);
    else if (a->fd[fd].type == 6) epoll_unref(a->fd[fd].obj);
    else if (a->fd[fd].type == 8) inotify_free(a->fd[fd].obj);
    else if (a->fd[fd].type == 10) {
        net_tcp_sock_close(a->fd[fd].obj);
    }
    else if (a->fd[fd].type == 11) pty_close(a->fd[fd].obj);
    else if (a->fd[fd].type == 2) ofd_unref(a->fd[fd].obj);
    else if (a->fd[fd].type == 12) { if (a->fd[fd].obj >= 0) unix_close(a->fd[fd].obj); }
    else if (a->fd[fd].type == 13) unix_unlisten(a->fd[fd].obj);
    else if (a->fd[fd].type == 16) net_tcp_accept_close();
    else if (a->fd[fd].type == 17) drm_close_node(a->fd[fd].obj);
    fdt_take();
    a->fd[fd] = (struct fdent){ 0 };
    app_fd_mark(a, fd, 0);
    fdt_give();
    app_fd_unclaim_mark(a, fd);
    return 0;
}
long app_pts_number(int fd) {
    struct app *a = cur(); if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    if (a->fd[fd].type != 11 || (a->fd[fd].obj & 1)) return -1;
    return a->fd[fd].obj >> 1;
}
int app_dup2(int oldfd, int newfd) {
    struct app *a = cur(); if (!a || oldfd < 0 || oldfd >= APP_NFD || !a->fd[oldfd].used) return -1;
    if (newfd < 0 || newfd >= APP_NFD) return -1;
    if (oldfd == newfd) return newfd;
    if (a->fd[newfd].used) epoll_forget_fd(a, newfd);
    if (a->fd[newfd].used && a->fd[newfd].type == 1) pipe_close_end(a->fd[newfd].obj, a->fd[newfd].write_end);
    else if (a->fd[newfd].used && a->fd[newfd].type == 3) memfd_unref(a->fd[newfd].obj);
    else if (a->fd[newfd].used && a->fd[newfd].type == 6) epoll_unref(a->fd[newfd].obj);
    else if (a->fd[newfd].used && a->fd[newfd].type == 8) inotify_free(a->fd[newfd].obj);
    else if (a->fd[newfd].used && a->fd[newfd].type == 10) net_tcp_sock_close(a->fd[newfd].obj);
    else if (a->fd[newfd].used && a->fd[newfd].type == 12 && a->fd[newfd].obj >= 0) unix_close(a->fd[newfd].obj);
    else if (a->fd[newfd].used && a->fd[newfd].type == 11) pty_close(a->fd[newfd].obj);
    else if (a->fd[newfd].used && a->fd[newfd].type == 17) drm_close_node(a->fd[newfd].obj);
    else if (a->fd[newfd].used && a->fd[newfd].type == 2) ofd_unref(a->fd[newfd].obj);
    fdt_take();
    app_fd_mark(a, newfd, 1);
    a->fd[newfd] = a->fd[oldfd];
    a->fd[newfd].used = 1;
    fdt_give();
    a->fd[newfd].cloexec = 0;
    if (a->fd[newfd].type == 1) pipe_open_end(a->fd[newfd].obj, a->fd[newfd].write_end);
    else if (a->fd[newfd].type == 3) memfd_ref(a->fd[newfd].obj);
    else if (a->fd[newfd].type == 6) epoll_ref(a->fd[newfd].obj);
    else if (a->fd[newfd].type == 8) inotify_ref(a->fd[newfd].obj);
    else if (a->fd[newfd].type == 10) net_tcp_sock_ref(a->fd[newfd].obj);
    else if (a->fd[newfd].type == 12 && a->fd[newfd].obj >= 0) unix_ref(a->fd[newfd].obj);
    else if (a->fd[newfd].type == 11) pty_ref(a->fd[newfd].obj);
    else if (a->fd[newfd].type == 17) drm_node_ref(a->fd[newfd].obj);
    else if (a->fd[newfd].type == 2) ofd_ref(a->fd[newfd].obj);
    return newfd;
}
int app_mkfifo(const char *path) { return fifo_make(path); }
int app_fifo_open(const char *path, int write) {
    struct app *a = cur(); if (!a) return -1;
    int idx = fifo_pipe(path); if (idx < 0) return -1;
    int fd = -1;
    fd = app_fd_claim(a);
    if (fd < 0) return -1;
    pipe_open_end(idx, write ? 1 : 0);
    a->fd[fd] = (struct fdent){ 1, 1, (uint8_t)(write ? 1 : 0), idx, {0}, 0 };
    return fd;
}

static void app_open_gl_watch(const char *path) {
    static const char *pats[] = { "dri/", "libEGL", "libgallium", "libGLESv2", "libgbm", "libdrm" };
    static const char *seen[16]; static int nseen;
    if (!path) return;
    int hit = 0;
    for (unsigned k = 0; k < sizeof pats / sizeof pats[0] && !hit; k++) {
        for (int i = 0; path[i]; i++) {
            int j = 0; while (pats[k][j] && path[i + j] == pats[k][j]) j++;
            if (!pats[k][j]) { hit = 1; break; }
        }
    }
    if (!hit) return;
    for (int i = 0; i < nseen; i++) if (strcmp(seen[i], path) == 0) return;
    if (nseen < 16) {
        static char store[16][192];
        int k = 0; while (path[k] && k < 191) { store[nseen][k] = path[k]; k++; }
        store[nseen][k] = 0;
        seen[nseen] = store[nseen];
        nseen++;
        kprintf("[glwatch] pid %d opened \"%s\"\n", app_current_pid(), path);
    }
}

int app_drm_prime_fd(uint32_t bo_handle) {
    struct app *a = cur(); if (!a || !bo_handle) return -1;
    int fd = app_fd_claim(a);
    if (fd < 0) return -1;
    a->fd[fd] = (struct fdent){ 1, 18, 1, (int)bo_handle, {0}, 0 };
    return fd;
}
int app_drm_prime_handle_of(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 18) return -1;
    return a->fd[fd].obj;
}

int app_open(const char *path, int flags) {
    struct app *a = cur(); if (!a) return -1;
    app_open_gl_watch(path);
    if (drm_is_node_path(path)) {
        int id = drm_open_node();
        if (id < 0) return -1;
        int fd = app_fd_claim(a);
        if (fd < 0) { drm_close_node(id); return -1; }
        a->fd[fd] = (struct fdent){ 1, 17, 1, id, {0}, 0 };
        int j = 0; while (path[j] && j < (int)sizeof a->fd[fd].path - 1) { a->fd[fd].path[j] = path[j]; j++; }
        a->fd[fd].path[j] = 0;
        a->fd[fd].cloexec = (flags & O_CLOEXEC) ? 1 : 0;
        return fd;
    }
    int is_pts = 1; { const char *pfx = "/dev/pts/"; for (int k = 0; pfx[k]; k++) if (path[k] != pfx[k]) { is_pts = 0; break; } }
    if (strcmp(path, "/dev/ptmx") == 0 || is_pts) {
        int id;
        if (strcmp(path, "/dev/ptmx") == 0) {
            id = pty_open(); if (id < 0) return -1;
        } else {
            int n = 0; const char *q = path + 9;
            if (*q < '0' || *q > '9') return -1;
            while (*q >= '0' && *q <= '9') n = n * 10 + (*q++ - '0');
            if (*q) return -1;
            if (!pty_pts_valid(n)) return -1;
            id = (n << 1) | 1;
            if (pty_ref(id) < 0) return -1;
        }
        int fd = -1;
        fd = app_fd_claim(a);
        if (fd < 0) { pty_close(id); return -1; }
        if (!(id & 1)) pty_disown(id);
        a->fd[fd] = (struct fdent){ 1, 11, 1, id, {0}, 0 };
        int j = 0; while (path[j] && j < (int)sizeof a->fd[fd].path - 1) { a->fd[fd].path[j] = path[j]; j++; }
        a->fd[fd].path[j] = 0;
        a->fd[fd].cloexec = (flags & O_CLOEXEC) ? 1 : 0;
        return fd;
    }
    struct statx st;
    int exists = (vfs_stat(path, &st) == 0);
    if (!exists) {
        if (!(flags & O_CREAT)) return -1;
        if (vfs_write(path, "", 0) < 0) return -1;
        st.stx_size = 0;
    } else if ((flags & O_TRUNC) && (flags & O_WRONLY)) {
        if (vfs_write(path, "", 0) < 0) return -1;
        st.stx_size = 0;
    }
    int fd = -1;
    fd = app_fd_claim(a);
    if (fd < 0) return -1;
    uint8_t wr = (flags & O_WRONLY) ? 1 : 0;
    a->fd[fd] = (struct fdent){ 1, 2, wr, 0, {0}, 0 };
    int j = 0; while (path[j] && j < (int)sizeof a->fd[fd].path - 1) { a->fd[fd].path[j] = path[j]; j++; }
    a->fd[fd].path[j] = 0;
    a->fd[fd].off = (flags & O_APPEND) ? (long)st.stx_size : 0;
    a->fd[fd].obj = ofd_new(a->fd[fd].off, (flags & O_APPEND) ? 1 : 0);
    a->fd[fd].cloexec = (flags & O_CLOEXEC) ? 1 : 0;
    return fd;
}
long app_lseek(int fd, long off, int whence) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || (a->fd[fd].type != 2 && a->fd[fd].type != 3)) return -1;
    if (whence == SEEK_DATA || whence == SEEK_HOLE) {
        int find_hole = (whence == SEEK_HOLE);
        long r;
        if (a->fd[fd].type == 3) {
            long size = (long)memfds[a->fd[fd].obj].size;
            if (off < 0 || off >= size) return -1;
            r = find_hole ? size : off;
        } else r = vfs_seek_data_hole(a->fd[fd].path, off, find_hole);
        if (r < 0) return -1;
        if (a->fd[fd].type == 2) file_off_set(a, fd, r); else a->fd[fd].off = r;
        return r;
    }
    long base = 0;
    if (whence == 1) base = (a->fd[fd].type == 2) ? file_off(a, fd) : a->fd[fd].off;
    else if (whence == 2) {
        if (a->fd[fd].type == 3) base = (long)memfds[a->fd[fd].obj].size;
        else { struct statx st; if (vfs_stat(a->fd[fd].path, &st) != 0) return -1; base = (long)st.stx_size; }
    }
    long n = base + off;
    if (n < 0) return -1;
    if (a->fd[fd].type == 2) file_off_set(a, fd, n); else a->fd[fd].off = n;
    return n;
}

long app_utimens(const char *path, long atime, long mtime) {
    long now = (long)rtc_unix();
    if (atime == UTIME_NOW) atime = now;
    if (mtime == UTIME_NOW) mtime = now;
    return vfs_utimes(path, atime, mtime);
}

long app_futimens(int fd, long atime, long mtime) {
    const char *p = app_fd_path(fd);
    if (!p) return -1;
    return app_utimens(p, atime, mtime);
}
int app_memfd_create(const char *name, int flags) {
    (void)flags;
    struct app *a = cur(); if (!a) return -1;
    int idx = memfd_alloc(name); if (idx < 0) return -1;
    int fd = -1;
    fd = app_fd_claim(a);
    if (fd < 0) { memfd_unref(idx); return -1; }
    a->fd[fd] = (struct fdent){ 1, 3, 1, idx, {0}, 0 };
    return fd;
}
int app_shm_fd(const char *name, int o_creat, int o_excl) {
    struct app *a = cur();
    if (!a || !name || !name[0]) return -22;
    int nlen = 0; while (name[nlen]) nlen++;
    if (nlen >= (int)sizeof memfds[0].name) return -36;
    int idx = -1, live = 0, created = 0, tried = 0;
  again:;
    uint64_t f = memfd_lock_take();
    for (int i = 0; i < NMEMFD; i++) {
        if (!memfds[i].used || !memfds[i].named) continue;
        int k = 0;
        while (memfds[i].name[k] && memfds[i].name[k] == name[k]) k++;
        if (!memfds[i].name[k] && !name[k]) { idx = i; break; }
    }
    if (idx >= 0 && o_creat && o_excl) { memfd_lock_give(f); return -17; }
    if (idx >= 0) memfds[idx].refs++;
    else if (o_creat) {
        idx = memfd_claim_nl(name, &live);
        if (idx >= 0) {
            created = 1;
            memfds[idx].named = 1;
            memfds[idx].refs++;
        }
    }
    memfd_lock_give(f);
    if (idx < 0 && o_creat && !tried && __atomic_load_n(&g_memfd_draining, __ATOMIC_ACQUIRE)) {
        tried = 1; memfd_reclaim(); goto again;
    }
    if (o_creat && (created || idx < 0)) memfd_claim_note(idx, live, name);
    if (idx < 0) return o_creat ? -28 : -2;
    int fd = -1;
    fd = app_fd_claim(a);
    if (fd < 0) { memfd_unref(idx); return -24; }
    a->fd[fd] = (struct fdent){ 1, 3, 1, idx, {0}, 0 };
    return fd;
}

int app_shm_unlink(const char *name) {
    if (!name || !name[0]) return -22;
    int idx = -1;
    uint64_t f = memfd_lock_take();
    for (int i = 0; i < NMEMFD; i++) {
        if (!memfds[i].used || !memfds[i].named) continue;
        int k = 0;
        while (memfds[i].name[k] && memfds[i].name[k] == name[k]) k++;
        if (!memfds[i].name[k] && !name[k]) { memfds[i].named = 0; idx = i; break; }
    }
    memfd_lock_give(f);
    if (idx < 0) return -2;
    memfd_unref(idx);
    return 0;
}

long app_memfd_seal(int fd, unsigned add) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 3) return -1;
    struct memfd *m = &memfds[a->fd[fd].obj];
    if (add && (m->seals & F_SEAL_SEAL)) return -1;
    m->seals |= add;
    return (long)m->seals;
}
long app_ftruncate(int fd, long len) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || len < 0) return -1;
    if (a->fd[fd].type == 2) return vfs_truncate(a->fd[fd].path, (uint64_t)len);
    if (a->fd[fd].type != 3) return -1;
    struct memfd *m = &memfds[a->fd[fd].obj];
    unsigned long n = (unsigned long)len;
    memfd_glk_take(m);
    long r = 0;
    if (n == m->size) goto out;
    if (n < m->size) {
        if (m->seals & (F_SEAL_SHRINK | F_SEAL_WRITE)) { r = -1; goto out; }
        m->size = n; goto out;
    }
    if (m->seals & (F_SEAL_GROW | F_SEAL_WRITE)) { r = -1; goto out; }
    if (memfd_grow(m, n) != 0) { r = -1; goto out; }
    for (unsigned long i = m->size; i < n; i++) m->buf[i] = 0;
    m->size = n;
  out:
    memfd_glk_give(m);
    return r;
}
long app_fsync(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    return a->fd[fd].type == 2 ? 0 : -1;
}
long app_sync_file_range(int fd, uint64_t offset, uint64_t nbytes, unsigned flags) {
    (void)offset; (void)nbytes; (void)flags;
    return app_fsync(fd);
}
void app_sync(void) { }
int app_timerfd_create(void) {
    struct app *a = cur(); if (!a) return -1;
    int fd = -1;
    fd = app_fd_claim(a);
    if (fd < 0) return -1;
    a->fd[fd] = (struct fdent){ 1, 4, 0, 0, {0}, 0 };
    return fd;
}
long app_timerfd_remaining_ms(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 4) return -1;
    if (!a->fd[fd].off) return 0;
    uint64_t now = timer_ms(), due = (uint64_t)a->fd[fd].off;
    return (due > now) ? (long)(due - now) : 0;
}
void app_timerfd_set_realtime(int fd, int on) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 4) return;
    a->fd[fd].write_end = on ? 1 : 0;
}
int app_timerfd_is_realtime(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 4) return 0;
    return a->fd[fd].write_end;
}
long app_timerfd_interval_ms(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 4) return 0;
    return (long)a->fd[fd].obj;
}

long app_timerfd_settime(int fd, long delay_ms, long interval_ms) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 4) return -1;
    if (interval_ms > 0x7fffffffl) interval_ms = 0x7fffffffl;
    uint64_t f = irq_save();
    a->fd[fd].off = (delay_ms <= 0) ? 0 : (long)(timer_ms() + (uint64_t)delay_ms);
    a->fd[fd].obj = (delay_ms > 0 && interval_ms > 0) ? (int)interval_ms : 0;
    irq_restore(f);
    return 0;
}
int app_eventfd_create(unsigned int initval, int flags) {
    struct app *a = cur(); if (!a) return -1;
    int fd = -1;
    fd = app_fd_claim(a);
    if (fd < 0) return -1;
    a->fd[fd] = (struct fdent){ 1, 5, (flags & EFD_SEMAPHORE) ? (uint8_t)1 : (uint8_t)0,
                                (flags & EFD_NONBLOCK) ? 1 : 0, {0}, (long)initval, (flags & EFD_CLOEXEC) ? (uint8_t)1 : (uint8_t)0 };
    return fd;
}

int app_inotify_init(void) {
    struct app *a = cur(); if (!a) return -1;
    int idx = inotify_new(); if (idx < 0) return -1;
    int fd = -1;
    fd = app_fd_claim(a);
    if (fd < 0) { inotify_free(idx); return -1; }
    a->fd[fd] = (struct fdent){ 1, 8, 0, idx, {0}, 0, 0 };
    return fd;
}
int app_inotify_add(int fd, const char *path, unsigned int mask) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 8) return -1;
    return inotify_add(a->fd[fd].obj, path, mask);
}
int app_inotify_rm(int fd, int wd) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 8) return -1;
    return inotify_rm(a->fd[fd].obj, wd);
}

static uint16_t g_ephemeral = 49152;

static volatile int ephem_lock;
static void ephem_take(void) {
    uint32_t spins = 0;
    while (__atomic_exchange_n(&ephem_lock, 1, __ATOMIC_ACQUIRE))
        if (++spins >= 1000) { spins = 0; task_yield(); }
}
static void ephem_give(void) { __atomic_store_n(&ephem_lock, 0, __ATOMIC_RELEASE); }

static uint16_t udp_bind_ephemeral(struct app *a, int fd) {
    ephem_take();
    uint16_t got = 0;
    for (int pass = 0; pass < 256 && !got; pass++) {
        if (g_ephemeral < 49152 || g_ephemeral > 65472) g_ephemeral = 49152;
        uint16_t base = g_ephemeral;
        uint64_t used = 0;
        for (int i = 0; i < MAX_APPS; i++) {
            if (!apps[i].used) continue;
            for (int f = 0; f < APP_NFD; f++) {
                if (!apps[i].fd[f].used) continue;
                int t = apps[i].fd[f].type;
                if (t != 9 && t != 15) continue;
                uint16_t d = (uint16_t)((uint16_t)apps[i].fd[f].off - base);
                if (d < 64) used |= 1ull << d;
            }
        }
        for (int d = 0; d < 64; d++)
            if (!(used & (1ull << d))) { got = (uint16_t)(base + d); break; }
        if (!got) g_ephemeral = (uint16_t)(base + 64);
    }
    if (got) {
        a->fd[fd].off = got;
        g_ephemeral = (uint16_t)(got + 1);
        if (g_ephemeral < 49152 || g_ephemeral > 65472) g_ephemeral = 49152;
    }
    ephem_give();
    return got;
}
static uint16_t g_inet_next_ephemeral = 45000;
static int inet_port_taken(uint16_t port) {
    for (int i = 0; i < MAX_APPS; i++) {
        if (!apps[i].used) continue;
        for (int f = 0; f < APP_NFD; f++)
            if (apps[i].fd[f].used && (apps[i].fd[f].type == 15) &&
                (uint16_t)apps[i].fd[f].off == port) return 1;
    }
    return 0;
}
long app_fd_port(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return 0;
    return a->fd[fd].off;
}
int app_inet_bind(int fd, uint16_t port) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    if (a->fd[fd].type != 10 && a->fd[fd].type != 9) return -1;
    if (port == 0) {
        ephem_take();
        for (int tries = 0; tries < 1000; tries++) {
            uint16_t p = g_inet_next_ephemeral++;
            if (g_inet_next_ephemeral > 60000) g_inet_next_ephemeral = 45000;
            if (!inet_port_taken(p)) { port = p; break; }
        }
        if (port) { a->fd[fd].off = port; ephem_give(); return 0; }
        ephem_give();
        return -1;
    } else if (inet_port_taken(port)) {
        return -2;
    }
    a->fd[fd].off = (long)port;
    return (int)port;
}
int app_inet_listen(int fd, int backlog) {
    (void)backlog;
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    if (a->fd[fd].type != 10) return -1;
    if (!a->fd[fd].off) {
        int p = app_inet_bind(fd, 0);
        if (p < 0) return -1;
    }
    if (a->fd[fd].obj >= 0) net_tcp_sock_close(a->fd[fd].obj);
    a->fd[fd].obj = -1;
    a->fd[fd].type = 15;
    return 0;
}
int app_inet_accept(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 15) return -1;
    uint16_t port = (uint16_t)a->fd[fd].off;
    if (net_tcp_accept_open(port, 1) != 0) return APP_FD_EAGAIN;
    int nfd = -1;
    nfd = app_fd_claim(a);
    if (nfd < 0) { net_tcp_accept_close(); return -1; }
    a->fd[nfd] = (struct fdent){ 1, 16, 0, -1, {0}, (long)port, 0 };
    return nfd;
}

int app_socket(int domain, int type) {
    struct app *a = cur(); if (!a) return -1;
    int nb = (type & 0x800) ? 1 : 0, coe = (type & 0x80000) ? 1 : 0;
    type &= 0xF;
    if (domain != 2 && domain != 1 ) return -1;
    if (type != 2 && type != 1 ) return -2;
    int fd = -1;
    fd = app_fd_claim(a);
    if (fd < 0) return -3;
    if (domain == 1) {
        a->fd[fd] = (struct fdent){ 1, 12, 0, -1, {0}, 0, 0, 0 };
        a->fd[fd].nonblock = (uint8_t)nb; a->fd[fd].cloexec = (uint8_t)coe;
        return fd;
    }
    if (type == 1) {
        int idx = net_tcp_sock_open();
        if (idx < 0) { app_fd_unclaim(a, fd); return -4; }
        a->fd[fd] = (struct fdent){ 1, 10, 0, idx, {0}, 0, 0 };
    } else {
        a->fd[fd] = (struct fdent){ 1, 9, 0, 0, {0}, 0, 0 };
    }
    a->fd[fd].nonblock = (uint8_t)nb; a->fd[fd].cloexec = (uint8_t)coe;
    return fd;
}
int app_unix_bind(int fd, const char *path) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 12) return -1;
    int i = 0; for (; path[i] && i < (int)sizeof a->fd[fd].path - 1; i++) a->fd[fd].path[i] = path[i];
    a->fd[fd].path[i] = 0;
    return path[i] ? -1 : 0;
}
int app_unix_listen(int fd) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 12) return -1;
    if (!a->fd[fd].path[0]) return -1;
    int lid = unix_listen(a->fd[fd].path);
    if (lid < 0) return -1;
    a->fd[fd].type = 13; a->fd[fd].obj = lid;
    return 0;
}
int app_unix_accept(int fd) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 13) return -1;
    int ep = unix_accept_nb(a->fd[fd].obj);
    if (ep < 0) return APP_FD_EAGAIN;
    int nf = -1;
    nf = app_fd_claim(a);
    if (nf < 0) { unix_close(ep); return -1; }
    a->fd[nf] = (struct fdent){ 1, 12, 0, ep, {0}, 0, 0 };
    a->fd[nf].nonblock = a->fd[fd].nonblock;
    return nf;
}
int app_unix_connect(int fd, const char *path) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 12) return -1;
    int ep = unix_connect(path);
    if (ep < 0) return -1;
    a->fd[fd].obj = ep;
    return 0;
}
int app_unix_send_fd(int sockfd, int fd) {
    struct app *a = cur(); if (!a) return -1;
    if (sockfd < 0 || sockfd >= APP_NFD || !a->fd[sockfd].used || a->fd[sockfd].type != 12) return -1;
    if (a->fd[sockfd].obj < 0) return -1;
    return app_scm_send(a->fd[sockfd].obj, fd);
}
int app_unix_txroom(int sockfd) {
    struct app *a = cur(); if (!a) return -1;
    if (sockfd < 0 || sockfd >= APP_NFD || !a->fd[sockfd].used || a->fd[sockfd].type != 12) return -1;
    if (a->fd[sockfd].obj < 0) return -1;
    return unix_txroom(a->fd[sockfd].obj);
}
int app_unix_recv_fd(int sockfd) {
    struct app *a = cur(); if (!a) return -1;
    if (sockfd < 0 || sockfd >= APP_NFD || !a->fd[sockfd].used || a->fd[sockfd].type != 12) return -1;
    if (a->fd[sockfd].obj < 0) return -1;
    return app_scm_recv(a->fd[sockfd].obj);
}

int app_unix_peek_fd(int sockfd) {
    struct app *a = cur(); if (!a) return -1;
    if (sockfd < 0 || sockfd >= APP_NFD || !a->fd[sockfd].used || a->fd[sockfd].type != 12) return -1;
    if (a->fd[sockfd].obj < 0) return -1;
    return app_scm_peek(a->fd[sockfd].obj);
}

int app_unix_shutdown(int fd, int how) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 12) return -1;
    if (a->fd[fd].obj < 0) return -1;
    return unix_shutdown(a->fd[fd].obj, how);
}
int app_unix_socketpair(int *out) {
    struct app *a = cur(); if (!a || !out) return -1;
    int x = -1, y = -1;
    if (unix_socketpair(&x, &y) != 0) return -1;
    int f0 = -1, f1 = -1;
    f0 = app_fd_claim(a);
    if (f0 >= 0) { a->fd[f0] = (struct fdent){ 1, 12, 0, x, {0}, 0, 0 }; }
    f1 = app_fd_claim(a);
    if (f0 < 0 || f1 < 0) {
        app_fd_unclaim(a, f0); app_fd_unclaim(a, f1);
        unix_close(x); unix_close(y);
        return -1;
    }
    a->fd[f1] = (struct fdent){ 1, 12, 0, y, {0}, 0, 0 };
    out[0] = f0; out[1] = f1;
    return 0;
}

int app_sock_localaddr(int fd, uint8_t ip[4], uint16_t *port) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    const uint8_t *me = net_ip();
    for (int i = 0; i < 4; i++) ip[i] = me[i];
    if (a->fd[fd].type == 9) { *port = (uint16_t)a->fd[fd].off; return 0; }
    if (a->fd[fd].type == 10) {
        uint8_t na[6];
        if (net_tcp_sock_getname(a->fd[fd].obj, na) == 0) {
            for (int i = 0; i < 4; i++) ip[i] = na[i];
            *port = (uint16_t)(na[4] | (na[5] << 8));
            return 0;
        }
        *port = 0; return 0;
    }
    return -1;
}

int app_sock_peeraddr(int fd, uint8_t ip[4], uint16_t *port) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    if (a->fd[fd].type != 9 && a->fd[fd].type != 10) return -1;
    for (int i = 0; i < 4; i++) ip[i] = a->fd[fd].peer_ip[i];
    *port = a->fd[fd].peer_port;
    return 0;
}

int app_connect(int fd, const uint8_t ip[4], int port) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -1;
    if (a->fd[fd].type == 9) {
        for (int i = 0; i < 4; i++) a->fd[fd].peer_ip[i] = ip[i];
        a->fd[fd].peer_port = (uint16_t)port;
        if (a->fd[fd].off == 0) {
            if (!udp_bind_ephemeral(a, fd)) return -1;
        }
        return 0;
    }
    if (a->fd[fd].type != 10) {
        kprintf("[tcp] connect REFUSED before any SYN: fd %d is type %d, not an "
                "AF_INET stream socket\n", fd, a->fd[fd].type);
        return -1;
    }
    return net_tcp_sock_connect(a->fd[fd].obj, ip, (uint16_t)port);
}
int app_setsockopt(int fd, int level, int optname, int val) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 10) return -1;
    return net_tcp_sock_setopt(a->fd[fd].obj, level, optname, val);
}
int app_getsockopt(int fd, int level, int optname, int *val) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 10) return -1;
    return net_tcp_sock_getopt(a->fd[fd].obj, level, optname, val);
}
int app_getsockname(int fd, unsigned char out[6]) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 10) return -1;
    return net_tcp_sock_getname(a->fd[fd].obj, out);
}
int app_getpeername(int fd, unsigned char out[6]) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 10) return -1;
    return net_tcp_sock_getpeer(a->fd[fd].obj, out);
}
int app_sock_bind(int fd, int port) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 9) return -1;
    if (port <= 0 || port > 65535) return -1;
    a->fd[fd].off = port;
    return 0;
}
long app_sendto(int fd, const uint8_t ip[4], int port, const void *buf, int len) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 9) return -1;
    if (a->fd[fd].off == 0 && !udp_bind_ephemeral(a, fd)) return -1;
    return net_udp_send(ip, (uint16_t)port, (uint16_t)a->fd[fd].off, buf, len) == 0 ? len : -1;
}
long app_recvfrom(int fd, void *buf, int max, uint8_t srcip[4], uint16_t *srcport) {
    struct app *a = cur(); if (!a) return -1;
    if (fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 9) return -1;
    if (a->fd[fd].off == 0) return -1;
    int tmo = a->fd[fd].nonblock ? 0 : 2000;
    long n = net_udp_recv((uint16_t)a->fd[fd].off, buf, max, srcip, srcport, tmo);
    if (n < 0 && a->fd[fd].nonblock) return APP_FD_EAGAIN;
    return n;
}
static int app_fd_claim_from(struct app *a, int lo) {
    int ai = app_slot(a), nf = -1;
    fdt_take();
    for (int i = lo; i < APP_NFD; i++)
        if (!a->fd[i].used && !(ai >= 0 && g_fd_claimed[ai][i])) { nf = i; app_fd_mark(a, i, 1); break; }
    fdt_give();
    return nf;
}

long app_fcntl(int fd, int cmd, long arg) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD) return -1;
    if (!a->fd[fd].used) {
        if (fd > 2) return -1;
        if (cmd == F_GETFD) return 0;
        if (cmd == F_SETFD) return 0;
        if (cmd == F_DUPFD || cmd == F_DUPFD_CLOEXEC) {
            int lo = (int)arg; if (lo < APP_FD_FIRST) lo = APP_FD_FIRST;
            if (lo >= APP_NFD) return -1;
            int nf = app_fd_claim_from(a, lo);
            if (nf < 0) return -1;
            a->fd[nf] = (struct fdent){ 1, 14, 1, fd, {0}, 0, 0 };
            a->fd[nf].cloexec = (cmd == F_DUPFD_CLOEXEC) ? 1 : 0;
            return nf;
        }
        return -1;
    }
    if (cmd == F_GETFD) return a->fd[fd].cloexec ? FD_CLOEXEC : 0;
    if (cmd == F_SETFD) { a->fd[fd].cloexec = (arg & FD_CLOEXEC) ? 1 : 0; return 0; }
    if (cmd == F_DUPFD || cmd == F_DUPFD_CLOEXEC) {
        int lo = (int)arg; if (lo < APP_FD_FIRST) lo = APP_FD_FIRST;
        int nf = app_fd_claim_from(a, lo);
        if (nf < 0) return -1;
        if (app_dup2(fd, nf) != nf) { app_fd_mark(a, nf, 0); return -1; }
        a->fd[nf].cloexec = (cmd == F_DUPFD_CLOEXEC) ? 1 : 0;
        return nf;
    }
    return -1;
}
int app_dup3(int oldfd, int newfd, int flags) {
    struct app *a = cur(); if (!a) return -1;
    if (oldfd == newfd) return -1;
    if (app_dup2(oldfd, newfd) != newfd) return -1;
    a->fd[newfd].cloexec = (flags & O_CLOEXEC) ? 1 : 0;
    return newfd;
}
long app_close_range(unsigned lo, unsigned hi, int flags) {
    struct app *a = cur(); if (!a) return -1;
    if (lo > hi) return -2;
    if (hi >= APP_NFD) hi = APP_NFD - 1;
    for (unsigned i = lo; i <= hi && i < APP_NFD; i++) {
        if (!a->fd[i].used) continue;
        if (flags & 4) a->fd[i].cloexec = 1;
        else app_fd_close((int)i);
    }
    return 0;
}
int app_fd_is_open(int fd) {
    struct app *a = cur();
    return (a && fd >= 0 && fd < APP_NFD && a->fd[fd].used) ? 1 : 0;
}

const char *app_fd_path_of(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return 0;
    if (a->fd[fd].type != 2) return 0;
    return a->fd[fd].path[0] ? a->fd[fd].path : 0;
}
const char *app_fd_path(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || a->fd[fd].type != 2) return 0;
    return a->fd[fd].path;
}
long app_sendfile(int out_fd, int in_fd, long *off, unsigned long count) {
    struct app *a = cur(); if (!a) return -1;
    if (in_fd  < 0 || in_fd  >= APP_NFD || !a->fd[in_fd].used)  return -1;
    if (out_fd < 0 || out_fd >= APP_NFD || !a->fd[out_fd].used) return -1;
    char buf[4096]; long total = 0;
    while ((unsigned long)total < count) {
        unsigned long chunk = count - (unsigned long)total;
        if (chunk > sizeof buf) chunk = sizeof buf;
        long got;
        if (*off >= 0) {
            if (a->fd[in_fd].type != 2) return total ? total : -1;
            got = vfs_pread(a->fd[in_fd].path, buf, chunk, (uint64_t)*off);
            if (got > 0) *off += got;
        } else {
            got = app_fd_read(in_fd, buf, chunk);
        }
        if (got <= 0) break;
        long w = app_fd_write(out_fd, buf, (unsigned long)got);
        if (w < 0) return total ? total : -1;
        total += w;
        if (w < got) break;
    }
    return total;
}

#define NEPOLL 32
#define EP_MAX 256
static struct epollobj { int used, refs, n; volatile int lk;
                         struct { int fd, events, last_ready, disarmed, owner; unsigned long data; } items[EP_MAX]; } epolls[NEPOLL];
static volatile int g_ep_lk;
static inline uint64_t ep_tab_take(void) {
    uint64_t f; __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    while (__atomic_exchange_n(&g_ep_lk, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    return f;
}
static inline void ep_tab_give(uint64_t f) {
    __atomic_store_n(&g_ep_lk, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
}
static void ep_lk_take(struct epollobj *e) {
    uint32_t spins = 0;
    while (__atomic_exchange_n(&e->lk, 1, __ATOMIC_ACQUIRE))
        if (++spins >= 1000) { spins = 0; task_yield(); }
}
static void ep_lk_give(struct epollobj *e) { __atomic_store_n(&e->lk, 0, __ATOMIC_RELEASE); }
static void epoll_ref(int idx) {
    if (idx < 0 || idx >= NEPOLL) return;
    uint64_t f = ep_tab_take();
    if (epolls[idx].used) epolls[idx].refs++;
    ep_tab_give(f);
}
static void epoll_unref(int idx) {
    if (idx < 0 || idx >= NEPOLL) return;
    uint64_t f = ep_tab_take();
    if (epolls[idx].used && --epolls[idx].refs <= 0) epolls[idx].used = 0;
    ep_tab_give(f);
}
static void epoll_forget_fd(struct app *a, int fd) {
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].epwatch) return;
    for (int f = 0; f < APP_NFD; f++) {
        if (!a->fd[f].used || a->fd[f].type != 6) continue;
        int idx = a->fd[f].obj;
        if (idx < 0 || idx >= NEPOLL) continue;
        struct epollobj *e = &epolls[idx];
        ep_lk_take(e);
        for (int i = 0; i < e->n; ) {
            if (e->items[i].fd == fd && e->items[i].owner == a->pid) e->items[i] = e->items[--e->n];
            else i++;
        }
        ep_lk_give(e);
    }
}

int app_epoll_create(void) {
    struct app *a = cur(); if (!a) return -1;
    int idx = -1;
    uint64_t tf = ep_tab_take();
    for (int i = 0; i < NEPOLL; i++) if (!epolls[i].used) { idx = i; break; }
    if (idx >= 0) { epolls[idx].used = 1; epolls[idx].refs = 1; epolls[idx].n = 0; }
    ep_tab_give(tf);
    if (idx < 0) return -1;
    int fd = -1; fd = app_fd_claim(a);
    if (fd < 0) { epoll_unref(idx); return -1; }
    a->fd[fd] = (struct fdent){ 1, 6, 0, idx, {0}, 0, 0 };
    return fd;
}
int app_epoll_ctl(int epfd, int op, int fd, unsigned events, unsigned long data) {
    struct app *a = cur();
    if (!a || epfd < 0 || epfd >= APP_NFD || !a->fd[epfd].used || a->fd[epfd].type != 6) return -9;
    if (fd < 0 || fd >= APP_NFD) return -9;
    if (op != EPOLL_CTL_DEL && !a->fd[fd].used) return -9;
    if (fd == epfd) return -22;
    struct epollobj *e = &epolls[a->fd[epfd].obj];
    int rc = -22;
    ep_lk_take(e);
    if (op == EPOLL_CTL_ADD) {
        rc = 0;
        for (int i = 0; i < e->n; i++) if (e->items[i].fd == fd) { rc = -17; break; }
        if (!rc && e->n >= EP_MAX) rc = -28;
        if (!rc) {
            e->items[e->n].fd = fd; e->items[e->n].events = (int)events; e->items[e->n].data = data;
            e->items[e->n].last_ready = 0;
            e->items[e->n].disarmed = 0;
            e->items[e->n].owner = a->pid;
            e->n++;
            a->fd[fd].epwatch = 1;
        }
    } else if (op == EPOLL_CTL_MOD) {
        rc = -2;
        for (int i = 0; i < e->n; i++) if (e->items[i].fd == fd) {
            e->items[i].events = (int)events; e->items[i].data = data;
            e->items[i].last_ready = 0;
            e->items[i].disarmed = 0;
            a->fd[fd].epwatch = 1;
            rc = 0;
            break;
        }
    } else if (op == EPOLL_CTL_DEL) {
        rc = -2;
        for (int i = 0; i < e->n; i++) if (e->items[i].fd == fd) { e->items[i] = e->items[--e->n]; rc = 0; break; }
    }
    ep_lk_give(e);
    return rc;
}
void app_epoll_dump_of(app_t *ap, int epfd) {
    struct app *a = (struct app *)ap;
    if (!a || epfd < 0 || epfd >= APP_NFD || !a->fd[epfd].used || a->fd[epfd].type != 6) return;
    struct epollobj *e = &epolls[a->fd[epfd].obj];
    for (int i = 0; i < e->n; i++)
        kprintf("[poll]   epfd %d: fd %d type %d want %x -> %x%s%s%s\n", epfd, e->items[i].fd,
                a->fd[e->items[i].fd].used ? a->fd[e->items[i].fd].type : -1,
                (unsigned)e->items[i].events,
                app_fd_ready(ap, e->items[i].fd,
                             e->items[i].events & ~(int)(EPOLLET | EPOLLONESHOT)),
                e->items[i].last_ready ? " (edge reported)" : "",
                (e->items[i].events & EPOLLONESHOT) ? " oneshot" : "",
                e->items[i].disarmed ? " DISARMED" : "");
}
void app_epoll_dump(int epfd) {
    struct app *a = cur();
    if (!a || epfd < 0 || epfd >= APP_NFD || !a->fd[epfd].used || a->fd[epfd].type != 6) {
        kprintf("[poll]   (fd %d is not an epoll instance)\n", epfd);
        return;
    }
    struct epollobj *e = &epolls[a->fd[epfd].obj];
    for (int i = 0; i < e->n; i++)
        kprintf("[poll]   fd %d type %d want %x -> %x%s%s%s\n", e->items[i].fd,
                app_fd_type(e->items[i].fd), (unsigned)e->items[i].events,
                app_fd_ready((app_t *)a, e->items[i].fd,
                             e->items[i].events & ~(int)(EPOLLET | EPOLLONESHOT)),
                e->items[i].last_ready ? " (edge already reported)" : "",
                (e->items[i].events & EPOLLONESHOT) ? " oneshot" : "",
                e->items[i].disarmed ? " DISARMED" : "");
}

int app_epoll_check(int epfd, struct epoll_event *out, int maxevents) {
    struct app *a = cur();
    if (!a || epfd < 0 || epfd >= APP_NFD || !a->fd[epfd].used || a->fd[epfd].type != 6) return -1;
    struct epollobj *e = &epolls[a->fd[epfd].obj];
    int k = 0;
    ep_lk_take(e);
    for (int i = 0; i < e->n && k < maxevents; i++) {
        if (e->items[i].disarmed) continue;
        int want = e->items[i].events & ~(int)(EPOLLET | EPOLLONESHOT);
        int re = app_fd_ready((app_t *)a, e->items[i].fd, want);
        int fire = (re > 0) && (!(e->items[i].events & EPOLLET) || !e->items[i].last_ready);
        e->items[i].last_ready = (re > 0);
        if (fire) {
            out[k].events = (unsigned)re; out[k].data = e->items[i].data; k++;
            if (e->items[i].events & EPOLLONESHOT) e->items[i].disarmed = 1;
        }
    }
    ep_lk_give(e);
    return k;
}

static void epoll_rearm_edge(struct app *a, int fd) {
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].epwatch) return;
    for (int j = 0; j < APP_NFD; j++) {
        if (!a->fd[j].used || a->fd[j].type != 6) continue;
        struct epollobj *e = &epolls[a->fd[j].obj];
        for (int i = 0; i < e->n; i++) {
            if (e->items[i].fd != fd || !e->items[i].last_ready) continue;
            if (!(e->items[i].events & EPOLLET)) continue;
            int want = e->items[i].events & ~(int)(EPOLLET | EPOLLONESHOT);
            if (!app_fd_ready((app_t *)a, fd, want)) continue;
            static int told;
            if (!told) {
                told = 1;
                kprintf("[poll] a post to fd %d found epfd %d's edge for it ALREADY REPORTED "
                        "(tid %d) -- re-arming; before M2062 this wake-up was dropped\n",
                        fd, j, task_current_id());
            }
            e->items[i].last_ready = 0;
        }
    }
}

unsigned long g_peerready_calls, g_peerready_hits;
void app_unix_peer_ready(int obj) {
    g_peerready_calls++;
    for (int i = 0; i < MAX_APPS; i++) {
        if (!apps[i].used) continue;
        for (int fd = 0; fd < APP_NFD; fd++)
            if (apps[i].fd[fd].used && apps[i].fd[fd].type == 12 &&
                apps[i].fd[fd].obj == obj) { g_peerready_hits++; goto found; }
    }
found:
    epoll_note_peer_ready(12, obj);
}

static void epoll_note_peer_ready(int fdtype, int obj) {
    {   extern volatile int g_lx_nappers;
        if (g_lx_nappers <= 0) return; }
    if (obj < 0) return;
    for (int k = 0; k < MAX_APPS; k++) {
        struct app *pa = &apps[k];
        if (!pa->used || pa->exited) continue;
        int holds = 0;
        for (int f = 0; f < APP_NFD; f++) {
            if (!pa->fd[f].used || pa->fd[f].type != fdtype) continue;
            if (pa->fd[f].obj != obj) continue;
            holds = 1;
            if (pa->fd[f].epwatch) epoll_rearm_edge(pa, f);
        }
        if (holds) app_wake_pollers(pa);
    }
}

void app_note_unix_peer_ready(int peer_ep) { epoll_note_peer_ready(12, peer_ep); }

static void epoll_note_post(struct app *a, int fd) { epoll_rearm_edge(a, fd); }
static void epoll_note_drain(struct app *a, int fd) {
    if (!a || fd < 0 || fd >= APP_NFD) return;
    if (!a->fd[fd].epwatch) return;
    for (int j = 0; j < APP_NFD; j++) {
        if (!a->fd[j].used || a->fd[j].type != 6) continue;
        struct epollobj *e = &epolls[a->fd[j].obj];
        for (int i = 0; i < e->n; i++) {
            if (e->items[i].fd != fd) continue;
            if (!e->items[i].last_ready) continue;
            if (!(e->items[i].events & EPOLLET)) continue;
            int want = e->items[i].events & ~(int)(EPOLLET | EPOLLONESHOT);
            if (!app_fd_ready((app_t *)a, fd, want)) e->items[i].last_ready = 0;
        }
    }
}

int app_seccomp_filter_install(const void *progv, int n) {
    struct app *a = cur(); if (!a) return -1;
    const struct bpf_insn *prog = (const struct bpf_insn *)progv;
    if (n <= 0 || n > BPF_MAXINSN || bpf_verify(prog, n) != 0) return -1;
    for (int i = 0; i < n; i++) a->seccomp_prog[i] = prog[i];
    a->seccomp_n = n;
    return 0;
}
int app_fd_is_redirected(app_t *ap, int fd) {
    struct app *a = (struct app *)ap;
    return a && fd >= 0 && fd < APP_NFD && a->fd[fd].used &&
           (a->fd[fd].type == 1 || a->fd[fd].type == 2 || a->fd[fd].type == 3);
}
int app_fd_ready(app_t *ap, int fd, int events) {
    struct app *a = (struct app *)ap;
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return POLLNVAL;
    int re = 0;
    if (a->fd[fd].type == 2) {
        if (events & POLLIN)  re |= POLLIN;
        if (events & POLLOUT) re |= POLLOUT;
    } else if (a->fd[fd].type == 1) {
        if (a->fd[fd].write_end) {
            if ((events & POLLOUT) && pipe_writable(a->fd[fd].obj)) re |= POLLOUT;
        } else {
            if ((events & POLLIN) && pipe_readable(a->fd[fd].obj)) re |= POLLIN;
        }
    } else if (a->fd[fd].type == 4) {
        if ((events & POLLIN) && a->fd[fd].off != 0 && (uint64_t)timer_ms() >= (uint64_t)a->fd[fd].off) re |= POLLIN;
    } else if (a->fd[fd].type == 5) {
        if ((events & POLLIN) && a->fd[fd].off > 0) re |= POLLIN;
        if ((events & POLLOUT) && (uint64_t)a->fd[fd].off < 0xfffffffffffffffeULL) re |= POLLOUT;
    } else if (a->fd[fd].type == 7) {
        if ((events & POLLIN) && !app_pid_alive(a->fd[fd].obj)) re |= POLLIN;
    } else if (a->fd[fd].type == 8) {
        if ((events & POLLIN) && inotify_ready(a->fd[fd].obj)) re |= POLLIN;
    } else if (a->fd[fd].type == 11) {
        if ((events & POLLIN) && pty_ready(a->fd[fd].obj)) re |= POLLIN;
        if ((events & POLLOUT) && pty_writable(a->fd[fd].obj)) re |= POLLOUT;
    } else if (a->fd[fd].type == 12) {
        if ((events & POLLIN) && a->fd[fd].obj >= 0 && unix_readable(a->fd[fd].obj)) re |= POLLIN;
        if ((events & POLLOUT) && a->fd[fd].obj >= 0 && unix_writable(a->fd[fd].obj)) re |= POLLOUT;
    } else if (a->fd[fd].type == 13) {
        if ((events & POLLIN) && unix_pending(a->fd[fd].obj)) re |= POLLIN;
    } else if (a->fd[fd].type == 15) {
        if ((events & POLLIN) && net_tcp_accept_ready((uint16_t)a->fd[fd].off)) re |= POLLIN;
    } else if (a->fd[fd].type == 16) {
        if ((events & POLLIN) && net_tcp_accept_readable()) re |= POLLIN;
        if (events & POLLOUT) re |= POLLOUT;
    } else if (a->fd[fd].type == 14) {
        struct app *src = a->out_to ? a->out_to : a;
        if ((events & POLLIN) && iq_has(src)) re |= POLLIN;
        if (events & POLLOUT) re |= POLLOUT;
    } else if (a->fd[fd].type == 9) {
        if ((events & POLLIN) && a->fd[fd].off != 0 && net_udp_readable((uint16_t)a->fd[fd].off)) re |= POLLIN;
        if (events & POLLOUT) re |= POLLOUT;
    } else if (a->fd[fd].type == 10) {
        if ((events & POLLIN)  && net_tcp_sock_readable(a->fd[fd].obj)) re |= POLLIN;
        if ((events & POLLOUT) && net_tcp_sock_writable(a->fd[fd].obj)) re |= POLLOUT;
    } else {
        return POLLNVAL;
    }
    return re;
}
int app_fd_nread(int fd, long *out) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used || !out) return APP_NREAD_ENOTTY;
    long n = -1;
    int ty = a->fd[fd].type;
    switch (ty) {
    case 1: {
        int q = -1;
        pipe_state(a->fd[fd].obj, 0, 0, &q, 0);
        n = q;
        break;
    }
    case 2: {
        struct statx st;
        if (vfs_stat(a->fd[fd].path, &st) != 0) return APP_NREAD_ENOTTY;
        if ((st.stx_mode & 0xF000) == 0x4000) return APP_NREAD_ENOTTY;
        long sz = (long)st.stx_size, off = file_off(a, fd);
        n = sz > off ? sz - off : 0;
        break;
    }
    case 3: {
        long sz = (long)memfds[a->fd[fd].obj].size, off = a->fd[fd].off;
        n = sz > off ? sz - off : 0;
        break;
    }
    case 8:
        n = inotify_nread(a->fd[fd].obj);
        break;
    case 9:
        n = a->fd[fd].off ? net_udp_nread((uint16_t)a->fd[fd].off) : 0;
        break;
    case 10:
        n = net_tcp_sock_nread(a->fd[fd].obj);
        if (n < 0) return APP_NREAD_EINVAL;
        break;
    case 11:
        n = pty_nread(a->fd[fd].obj);
        break;
    case 12:
        n = unix_nread(a->fd[fd].obj);
        if (n < 0) return APP_NREAD_EINVAL;
        break;
    case 13: case 15:
        return APP_NREAD_EINVAL;
    case 14: {
        struct app *src = a->out_to ? a->out_to : a;
        n = iq_count(src);
        break;
    }
    default: {
        static uint32_t moaned;
        if (ty < 32 && !(moaned & (1u << ty))) {
            moaned |= (1u << ty);
            kprintf("[linuxabi] FIONREAD: fd type %d keeps no byte count; answering ENOTTY\n", ty);
        }
        return APP_NREAD_ENOTTY;
    }
    }
    if (n < 0) return APP_NREAD_ENOTTY;
    *out = n;
    return 0;
}

#define SOCKF_REUSEADDR  (1u << 0)
#define SOCKF_KEEPALIVE  (1u << 1)
#define SOCKF_BROADCAST  (1u << 2)
#define SOCKF_PASSCRED   (1u << 3)
#define SOCKF_NODELAY    (1u << 4)
#define SOCKF_OOBINLINE  (1u << 5)
#define SOCKF_DONTROUTE  (1u << 6)
#define SOCKF_REUSEPORT  (1u << 7)
#define SOCKF_IP_RECVERR  (1u << 8)
#define SOCKF_IP_PKTINFO  (1u << 9)
#define SOCKF_IP_FREEBIND (1u << 10)

static int fd_is_sock(int ty) {
    return ty == 9 || ty == 10 || ty == 12 || ty == 13 || ty == 15 || ty == 16;
}
static int fd_sock_type(int ty)   { return ty == 9 ? 2 : 1 ; }
static int fd_sock_domain(int ty) { return (ty == 12 || ty == 13) ? 1 : 2 ; }
static int fd_sock_listening(int ty) { return ty == 13 || ty == 15; }
static int fd_sock_capacity(int ty) {
    if (ty == 12 || ty == 13) return unix_ring_bytes();
    if (ty == 10 || ty == 15 || ty == 16) return net_tcp_sock_bufbytes();
    return 8192;
}

static uint32_t sockopt_flagbit(int opt) {
    switch (opt) {
    case 2:  return SOCKF_REUSEADDR;
    case 5:  return SOCKF_DONTROUTE;
    case 6:  return SOCKF_BROADCAST;
    case 9:  return SOCKF_KEEPALIVE;
    case 10: return SOCKF_OOBINLINE;
    case 15: return SOCKF_REUSEPORT;
    case 16: return SOCKF_PASSCRED;
    default: return 0;
    }
}

int app_sock_getopt(int fd, int level, int opt, void *out, int max) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -9;
    int ty = a->fd[fd].type;
    if (!fd_is_sock(ty)) return -88;
    if (!out || max < 4) return -14;
    int32_t v;
    if (level == 6 ) {
        if (opt == 1 ) { v = (a->fd[fd].sockflags & SOCKF_NODELAY) ? 1 : 0; goto give4; }
        return -92;
    }
    if (level == 0 ) {
        switch (opt) {
        case 11: v = (a->fd[fd].sockflags & SOCKF_IP_RECVERR)  ? 1 : 0; break;
        case 8:  v = (a->fd[fd].sockflags & SOCKF_IP_PKTINFO)  ? 1 : 0; break;
        case 15: v = (a->fd[fd].sockflags & SOCKF_IP_FREEBIND) ? 1 : 0; break;
        case 1:  v = 0;  break;
        case 2:  v = 64; break;
        default: return -92;
        }
        *(int32_t *)out = v;
        return 4;
    }
    if (level != 1 ) return -92;
    switch (opt) {
    case 3:  v = fd_sock_type(ty); break;
    case 4:  v = 0; break;
    case 7:  v = a->fd[fd].sndbuf ? a->fd[fd].sndbuf : fd_sock_capacity(ty); break;
    case 8:  v = a->fd[fd].rcvbuf ? a->fd[fd].rcvbuf : fd_sock_capacity(ty); break;
    case 17: {
        if (max < 12) return -14;
        int pid = (ty == 12) ? unix_peer_pid(a->fd[fd].obj) : 0;
        if (pid < 0) pid = 0;
        int32_t *u = (int32_t *)out;
        u[0] = pid; u[1] = 0; u[2] = 0;
        return 12;
    }
    case 18: case 19: v = 1; break;
    case 20: case 21: {
        if (max < 16) return -14;
        int64_t *t = (int64_t *)out;
        t[0] = 0; t[1] = 0;
        return 16;
    }
    case 13: {
        if (max < 8) return -14;
        int32_t *l = (int32_t *)out;
        l[0] = 0; l[1] = 0;
        return 8;
    }
    case 30: v = fd_sock_listening(ty) ? 1 : 0; break;
    case 38: v = 0; break;
    case 39: v = fd_sock_domain(ty); break;
    default: {
        uint32_t bit = sockopt_flagbit(opt);
        if (!bit) {
            static uint32_t moaned[8];
            if (opt >= 0 && opt < 256 && !(moaned[opt >> 5] & (1u << (opt & 31)))) {
                moaned[opt >> 5] |= 1u << (opt & 31);
                kprintf("[sock] getsockopt(level %d, option %d) is not implemented -- "
                        "answering ENOPROTOOPT rather than 0\n", level, opt);
            }
            return -92;
        }
        v = (a->fd[fd].sockflags & bit) ? 1 : 0;
        break;
    }
    }
give4:
    *(int32_t *)out = v;
    return 4;
}

int app_sock_setopt(int fd, int level, int opt, const void *in, int len) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) return -9;
    int ty = a->fd[fd].type;
    if (!fd_is_sock(ty)) return -88;
    int32_t v = 0;
    if (in && len >= 4) v = *(const int32_t *)in;
    if (level == 6 ) {
        if (opt == 1) { if (v) a->fd[fd].sockflags |= SOCKF_NODELAY; else a->fd[fd].sockflags &= ~SOCKF_NODELAY; return 0; }
        return -92;
    }
    if (level == 0 ) {
        switch (opt) {
        case 11: if (v) a->fd[fd].sockflags |= SOCKF_IP_RECVERR;  else a->fd[fd].sockflags &= ~SOCKF_IP_RECVERR;  return 0;
        case 8:  if (v) a->fd[fd].sockflags |= SOCKF_IP_PKTINFO;  else a->fd[fd].sockflags &= ~SOCKF_IP_PKTINFO;  return 0;
        case 15: if (v) a->fd[fd].sockflags |= SOCKF_IP_FREEBIND; else a->fd[fd].sockflags &= ~SOCKF_IP_FREEBIND; return 0;
        case 1: case 2: case 10:
            return 0;
        default: {
            static uint32_t moaned_ip[8];
            if (opt >= 0 && opt < 256 && !(moaned_ip[opt >> 5] & (1u << (opt & 31)))) {
                moaned_ip[opt >> 5] |= 1u << (opt & 31);
                kprintf("[sock] setsockopt(SOL_IP, option %d) is not implemented -- "
                        "answering ENOPROTOOPT rather than pretending it took\n", opt);
            }
            return -92;
        }
        }
    }
    if (level != 1 ) {
        static uint32_t moaned_lv;
        if (level >= 0 && level < 32 && !(moaned_lv & (1u << level))) {
            moaned_lv |= 1u << level;
            kprintf("[sock] setsockopt(level %d, option %d): this level is not implemented -- "
                    "answering ENOPROTOOPT\n", level, opt);
        }
        return -92;
    }
    switch (opt) {
    case 7: case 8: {
        if (len < 4) return -14;
        if (v < 0) return -22;
        int cap = fd_sock_capacity(ty);
        int got = v * 2;
        if (got < 2048) got = 2048;
        if (got > cap) got = cap;
        if (opt == 7) a->fd[fd].sndbuf = got; else a->fd[fd].rcvbuf = got;
        return 0;
    }
    case 13: case 20: case 21:
        return 0;
    case 4: return -92;
    case 3: case 30: case 38: case 39: return -92;
    default: {
        uint32_t bit = sockopt_flagbit(opt);
        if (!bit) {
            static uint32_t moaned[8];
            if (opt >= 0 && opt < 256 && !(moaned[opt >> 5] & (1u << (opt & 31)))) {
                moaned[opt >> 5] |= 1u << (opt & 31);
                kprintf("[sock] setsockopt(level %d, option %d) is not implemented -- "
                        "answering ENOPROTOOPT rather than pretending it took\n", level, opt);
            }
            return -92;
        }
        if (v) a->fd[fd].sockflags |= bit; else a->fd[fd].sockflags &= ~bit;
        return 0;
    }
    }
}

void app_fd_print(int fd) {
    struct app *a = cur();
    if (!a || fd < 0 || fd >= APP_NFD || !a->fd[fd].used) { kprintf("fd %d: not open", fd); return; }
    int ty = a->fd[fd].type, obj = a->fd[fd].obj;
    int nb = a->fd[fd].nonblock, cx = a->fd[fd].cloexec;
    switch (ty) {
    case 1: {
        int ro = -1, wo = -1, q = -1, hw = -1;
        pipe_state(obj, &ro, &wo, &q, &hw);
        kprintf("pipe %d %s-end readers=%d writers=%d queued=%d ever_had_writer=%d nonblock=%d cloexec=%d",
                obj, a->fd[fd].write_end ? "write" : "read", ro, wo, q, hw, nb, cx);
        break;
    }
    case 2: kprintf("file '%s' off=%ld nonblock=%d cloexec=%d", a->fd[fd].path, file_off(a, fd), nb, cx); break;
    case 3: kprintf("memfd obj %d off=%ld nonblock=%d cloexec=%d", obj, a->fd[fd].off, nb, cx); break;
    case 12: kprintf("AF_UNIX ep %d rx_queued=%ld readable=%d TX_queued=%ld tx_room=%d "
                     "peer_reader_waiting=%d nonblock=%d cloexec=%d",
                     obj, unix_nread(obj), unix_readable(obj), unix_txqueued(obj),
                     unix_txroom(obj), unix_peer_reader_waiting(obj), nb, cx); break;
    case 10: kprintf("AF_INET stream sock %d queued=%ld nonblock=%d cloexec=%d",
                     obj, net_tcp_sock_nread(obj), nb, cx); break;
    case 14: kprintf("console alias, %d key(s) queued, nonblock=%d", iq_count(a->out_to ? a->out_to : a), nb); break;
    default: kprintf("fd type %d obj %d nonblock=%d cloexec=%d", ty, obj, nb, cx); break;
    }
}

int app_live_pids(int *out, int max) {
    int n = 0;
    for (int i = 0; i < MAX_APPS && n < max; i++) {
        struct app *a = &apps[i];
        if (!a->used || a->exited || !a->lxcalls) continue;
        out[n++] = a->pid;
    }
    return n;
}
int app_thread_count(int pid) {
    struct app *a = app_by_pid(pid); if (!a) return -1;
    int n = 0;
    for (int t = 0; t <= APP_MAXTHREAD; t++) {
        task_t *tk = (t == APP_MAXTHREAD) ? a->task : a->thr[t];
        if (tk && task_state_of(tk) != TASK_DEAD) n++;
    }
    return n;
}

void app_wake_pollers(struct app *a) {
    extern volatile unsigned char g_lx_pollnap[64];
    if (!a) return;
    for (int t = 0; t <= APP_MAXTHREAD; t++) {
        task_t *tk = (t == APP_MAXTHREAD) ? a->task : a->thr[t];
        if (!tk) continue;
        if (task_state_of(tk) != TASK_BLOCKED) continue;
        if (!g_lx_pollnap[tk->id & 63]) continue;
        task_wake(tk);
    }
}

void app_unix_fds_report(int pid) {
    struct app *a = app_by_pid(pid); if (!a) { kprintf("[fds] pid %d: gone\n", pid); return; }
    int shown = 0;
    for (int i = 0; i < APP_NFD; i++) {
        if (!a->fd[i].used || a->fd[i].type != 12) continue;
        int ep = a->fd[i].obj;
        if (shown++ == 0) kprintf("[fds] pid %d AF_UNIX descriptors:\n", pid);
        kprintf("[fds]   fd %d = ep %d  readable=%d rx_queued=%ld  tx_queued=%ld tx_room=%d\n",
                i, ep, unix_readable(ep), unix_nread(ep), unix_txqueued(ep), unix_txroom(ep));
        if (shown >= 12) { kprintf("[fds]   (more, not shown)\n"); break; }
    }
    if (!shown) kprintf("[fds] pid %d holds NO AF_UNIX descriptor at all\n", pid);

    for (int i = 0; i < APP_NFD; i++) {
        if (!a->fd[i].used || a->fd[i].type != 6) continue;
        kprintf("[fds] pid %d epoll instance fd %d:\n", pid, i);
        app_epoll_dump_of((app_t *)a, i);
    }
}

int app_biggest_pid(void) {
    int best = -1, bestn = 0;
    for (int i = 0; i < MAX_APPS; i++) {
        struct app *a = &apps[i];
        if (!a->used || a->exited) continue;
        int n = 0;
        for (int t = 0; t < APP_MAXTHREAD; t++)
            if (a->thr[t] && task_state_of(a->thr[t]) != TASK_DEAD) n++;
        if (n > bestn) { bestn = n; best = a->pid; }
    }
    return best;
}

void app_wait_summary(int pid) {
    struct app *a = app_by_pid(pid);
    if (!a) { kprintf("[wait] pid %d is gone\n", pid); return; }
    static const char *const stname[] = { "READY", "RUNNING", "BLOCKED", "DEAD", "STOPPED" };
    struct { uint64_t wchan; int n; int st; const char *name; } g[24];
    int ng = 0, total = 0, nst[5] = { 0, 0, 0, 0, 0 };
    for (int t = 0; t <= APP_MAXTHREAD; t++) {
        task_t *tk = (t == APP_MAXTHREAD) ? a->task : a->thr[t];
        if (!tk || task_state_of(tk) == TASK_DEAD) continue;
        total++;
        int st = (int)task_state_of(tk);
        if (st >= 0 && st < 5) nst[st]++;
        if (st != TASK_BLOCKED) continue;
        int f = -1;
        for (int i = 0; i < ng; i++) if (g[i].wchan == tk->wchan) { f = i; break; }
        if (f < 0 && ng < 24) { f = ng++; g[f].wchan = tk->wchan; g[f].n = 0;
                                g[f].st = st; g[f].name = task_name_of(tk); }
        if (f >= 0) g[f].n++;
    }
    kprintf("[wait] pid %d%s: %d threads -- %d READY %d RUNNING %d BLOCKED %d STOPPED, "
            "on %d distinct places\n",
            pid, a->exited ? " (EXITED)" : "", total,
            nst[TASK_READY], nst[TASK_RUNNING], nst[TASK_BLOCKED], nst[TASK_STOPPED], ng);
    if (nst[TASK_STOPPED] && !nst[TASK_READY] && !nst[TASK_RUNNING] && !nst[TASK_BLOCKED])
        kprintf("[wait]   every thread is STOPPED: this process is DEAD (exit_group or a fatal "
                "signal stopped its siblings), not hung. Look for why it exited, not for a "
                "lost wakeup.\n");
    for (int i = 0; i < ng; i++)
        kprintf("[wait]   %d thread(s) %s at wchan=%p (e.g. '%s')\n",
                g[i].n, stname[g[i].st], (void *)g[i].wchan, g[i].name);
}

void app_pipe_peers(int idx) {
    kprintf("[pipe] who else holds pipe object %d:\n", idx);
    int found = 0;
    for (int i = 0; i < MAX_APPS; i++) {
        struct app *a = &apps[i];
        if (!a->used) continue;
        for (int f = 0; f < APP_NFD; f++) {
            if (!a->fd[f].used || a->fd[f].type != 1 || a->fd[f].obj != idx) continue;
            found++;
            kprintf("[pipe]   pid %d fd %d = %s end%s%s\n",
                    a->pid, f, a->fd[f].write_end ? "WRITE" : "read",
                    a->exited ? " (process EXITED)" : "",
                    a->zombie ? " (zombie)" : "");
            if (a->fd[f].write_end) {
                for (int t = 0; t < APP_MAXTHREAD; t++) {
                    task_t *tk = a->thr[t];
                    if (!tk) continue;
                    kprintf("[pipe]     thread %d '%s' state=%d wchan=%p\n",
                            tk->id, task_name_of(tk), (int)task_state_of(tk),
                            (void *)tk->wchan);
                }
                if (a->task)
                    kprintf("[pipe]     main %d '%s' state=%d wchan=%p\n",
                            a->task->id, task_name_of(a->task),
                            (int)task_state_of(a->task), (void *)a->task->wchan);
            }
        }
    }
    if (!found) kprintf("[pipe]   NOBODY -- the object has no descriptors at all, which cannot be\n");
}

void app_fd_dump(const char *why) {
    struct app *a = cur(); if (!a) return;
    int n = 0;
    kprintf("[fd] pid %d open descriptors (%s):\n", a->pid, why ? why : "");
    for (int i = 0; i < APP_NFD; i++) {
        if (!a->fd[i].used) continue;
        kprintf("[fd]   %d = ", i);
        app_fd_print(i);
        kprintf("\n");
        n++;
        if (n >= 48) { kprintf("[fd]   ... (stopping at 48)\n"); break; }
    }
    if (!n) kprintf("[fd]   NONE -- not one descriptor is open, so 0/1/2 are the console alias\n");
}

int app_pidfd_open(int pid) {
    struct app *a = cur(); if (!a) return -1;
    if (!app_pid_alive(pid)) return -1;
    int fd = -1; fd = app_fd_claim(a);
    if (fd < 0) return -1;
    a->fd[fd] = (struct fdent){ 1, 7, 0, pid, {0}, 0, 0 };
    return fd;
}
int app_pidfd_send_signal(int pidfd, int sig) {
    struct app *a = cur();
    if (!a || pidfd < 0 || pidfd >= APP_NFD || !a->fd[pidfd].used || a->fd[pidfd].type != 7) return -1;
    struct app *t = app_by_pid(a->fd[pidfd].obj);
    if (!t || t->exited) return -1;
    app_request_signal(t, sig);
    return 0;
}
int app_pidfd_getfd(int pidfd, int targetfd) {
    struct app *a = cur();
    if (!a || pidfd < 0 || pidfd >= APP_NFD || !a->fd[pidfd].used || a->fd[pidfd].type != 7) return -1;
    struct app *t = app_by_pid(a->fd[pidfd].obj);
    if (!t || t->exited || targetfd < 0 || targetfd >= APP_NFD || !t->fd[targetfd].used) return -1;
    int fd = -1; fd = app_fd_claim(a);
    if (fd < 0) return -1;
    a->fd[fd] = t->fd[targetfd];
    a->fd[fd].cloexec = 0;
    return fd;
}
long app_getdents64(void *buf, unsigned long max, int start) {
    vfs_dirent *ents = kmalloc(128 * sizeof *ents);
    if (!ents) return -1;
    int n = vfs_list(ents, 128);
    if (n < 0) { kfree(ents); return -1; }
    unsigned long off = 0;
    for (int i = (start < 0 ? 0 : start); i < n; i++) {
        const char *nm = ents[i].name;
        int nl = 0; while (nm[nl]) nl++;
        int isdir = (nl > 0 && nm[nl - 1] == '/');
        int dlen = isdir ? nl - 1 : nl;
        unsigned short reclen = (unsigned short)((19 + (unsigned)dlen + 1 + 7) & ~7u);
        if (off + reclen > max) break;
        unsigned char *rec = (unsigned char *)buf + off;
        *(unsigned long  *)(rec +  0) = (unsigned long)(i + 1);
        *(long           *)(rec +  8) = (long)(i + 1);
        *(unsigned short *)(rec + 16) = reclen;
        rec[18] = isdir ? DT_DIR : DT_REG;
        for (int k = 0; k < dlen; k++) rec[19 + k] = (unsigned char)nm[k];
        rec[19 + dlen] = 0;
        off += reclen;
    }
    kfree(ents);
    return (long)off;
}
long app_prctl(int option, uint64_t arg2) {
    struct app *a = cur(); if (!a) return -1;
    if (option == PR_SET_NAME) {
        const char *nm = (const char *)arg2; if (!nm) return -1;
        int i = 0; while (nm[i] && i < 15) { a->titlebuf[i] = nm[i]; i++; }
        a->titlebuf[i] = 0; a->title = a->titlebuf;
        return 0;
    }
    if (option == PR_GET_NAME) {
        char *out = (char *)arg2; if (!out) return -1;
        const char *t = a->title ? a->title : "";
        int i = 0; while (t[i] && i < 15) { out[i] = t[i]; i++; } out[i] = 0;
        return 0;
    }
    if (option == PR_SET_PDEATHSIG) { a->pdeathsig = (int)arg2; return 0; }
    if (option == PR_GET_PDEATHSIG) {
        int *out = (int *)arg2; if (!out) return -1;
        *out = a->pdeathsig;
        return 0;
    }
    return -1;
}
long app_splice(int in_fd, int out_fd, unsigned long len) {
    struct app *a = cur(); if (!a) return -1;
    int i = fd_pipe_idx(a, in_fd, 0), o = fd_pipe_idx(a, out_fd, 1);
    if (i < 0 || o < 0) return -1;
    return pipe_splice(i, o, len);
}
long app_tee(int in_fd, int out_fd, unsigned long len) {
    struct app *a = cur(); if (!a) return -1;
    int i = fd_pipe_idx(a, in_fd, 0), o = fd_pipe_idx(a, out_fd, 1);
    if (i < 0 || o < 0) return -1;
    return pipe_tee(i, o, len);
}
int app_seccomp_filter_active(app_t *ap) { return ap && ((struct app *)ap)->seccomp_n > 0; }
long app_seccomp_filter_check(app_t *ap, uint64_t nr, uint64_t a0, uint64_t a1, uint64_t a2) {
    struct app *a = (struct app *)ap;
    struct bpf_ctx ctx = { (uint32_t)nr, (uint32_t)a0, (uint32_t)a1, (uint32_t)a2, 0 };
    return bpf_run_prog(a->seccomp_prog, a->seccomp_n, &ctx);
}
static void app_fd_fork(struct app *child, struct app *parent) {
    for (int i = 0; i < APP_NFD; i++) {
        child->fd[i] = parent->fd[i];
        if (parent->fd[i].used && parent->fd[i].type == 1) pipe_open_end(parent->fd[i].obj, parent->fd[i].write_end);
        else if (parent->fd[i].used && parent->fd[i].type == 3) memfd_ref(parent->fd[i].obj);
        else if (parent->fd[i].used && parent->fd[i].type == 6) epoll_ref(parent->fd[i].obj);
        else if (parent->fd[i].used && parent->fd[i].type == 8) inotify_ref(parent->fd[i].obj);
        else if (parent->fd[i].used && parent->fd[i].type == 10) net_tcp_sock_ref(parent->fd[i].obj);
        else if (parent->fd[i].used && parent->fd[i].type == 12) unix_ref(parent->fd[i].obj);
        else if (parent->fd[i].used && parent->fd[i].type == 11) pty_ref(parent->fd[i].obj);
        else if (parent->fd[i].used && parent->fd[i].type == 17) drm_node_ref(parent->fd[i].obj);
        else if (parent->fd[i].used && parent->fd[i].type == 2) ofd_ref(parent->fd[i].obj);
    }
}
static void app_fd_release(struct app *a) {
    for (int i = 0; i < APP_NFD; i++) if (a->fd[i].used) {
        if (a->fd[i].type == 1) pipe_close_end(a->fd[i].obj, a->fd[i].write_end);
        else if (a->fd[i].type == 3) memfd_unref(a->fd[i].obj);
        else if (a->fd[i].type == 6) epoll_unref(a->fd[i].obj);
        else if (a->fd[i].type == 8) inotify_free(a->fd[i].obj);
        else if (a->fd[i].type == 10) net_tcp_sock_close(a->fd[i].obj);
        else if (a->fd[i].type == 12) { if (a->fd[i].obj >= 0) unix_close(a->fd[i].obj); }
        else if (a->fd[i].type == 13) unix_unlisten(a->fd[i].obj);
        else if (a->fd[i].type == 11) pty_close(a->fd[i].obj);
        else if (a->fd[i].type == 17) drm_close_node(a->fd[i].obj);
        else if (a->fd[i].type == 2) ofd_unref(a->fd[i].obj);
        a->fd[i].used = 0;
        app_fd_mark(a, i, 0);
        app_fd_unclaim_mark(a, i);
    }
}

void app_set_next_env(const char *e) {
    for (int k = 0; k < LX_PEND_ENV; k++)
        if (!g_pend_env_extra[k]) { g_pend_env_extra[k] = e; return; }
    kprintf("[lx] env queue FULL (%d): '%s' will NOT be in the next process's "
            "environment\n", LX_PEND_ENV, e ? e : "?");
}

static long app_fork_common(struct registers *r, uint64_t child_rsp, int share_vm) {
    struct app *p = cur();
    if (!p || !r) return -1;

    if (p->rlim_nproc) {
        uint64_t nch = 0;
        for (int i = 0; i < MAX_APPS; i++) if (apps[i].used && !apps[i].exited && apps[i].parent == p->pid) nch++;
        if (nch >= p->rlim_nproc) return -1;
    }

    struct app *a = app_slot_claim();
    if (!a) return -1;

    memset(a, 0, sizeof(*a));
    a->used = 1;
    app_slot_publish(a);
        app_fd_claims_reset(a);
    a->pid = app_new_pid();
    int ti = 0; const char *pt = p->title ? p->title : "app";
    while (pt[ti] && ti < 16) { a->titlebuf[ti] = pt[ti]; ti++; }
    const char *sfx = " (fork)"; for (int s = 0; sfx[s] && ti < 23; s++) a->titlebuf[ti++] = sfx[s];
    a->titlebuf[ti] = 0; a->title = a->titlebuf;
    grid_clear(a);

    a->cr3 = vmm_create_address_space();
    if (!a->cr3) { a->used = 0; return -1; }
    if (vmm_fork_cow(a->cr3) != 0) { vmm_destroy_address_space(a->cr3); a->used = 0; return -1; }
    app_tlb_sync(p);
    if (share_vm) a->vfork_parent = p->pid;

    a->entry = p->entry; a->ustack = p->ustack; a->heap_end = p->heap_end;
    a->mmap_next = p->mmap_next; a->nvma = p->nvma; a->aslr_mmap_base = p->aslr_mmap_base;
    for (int i = 0; i < APP_MAXVMA; i++) a->vma[i] = p->vma[i];
    for (int i = 0; i < a->nvma; i++) if (a->vma[i].mfd >= 0) memfd_ref(a->vma[i].mfd);
    for (int i = 0; i < APP_NSIG; i++) {
        a->sig_handler[i] = p->sig_handler[i];
        a->sig_flags[i] = p->sig_flags[i];
        a->sig_samask[i] = p->sig_samask[i];
    }
    a->lxabi = p->lxabi;
    a->sig_restorer = p->sig_restorer; a->curcol = p->curcol;
    a->out_to = p->out_to;
    a->rlim_nproc = p->rlim_nproc;
    a->rlim_as = p->rlim_as; a->rlim_data = p->rlim_data;
    a->rlim_nofile = p->rlim_nofile;
    a->rlim_cpu = p->rlim_cpu;
    a->rlim_fsize = p->rlim_fsize;
    a->rlim_memlock = p->rlim_memlock;
    a->rlim_core = p->rlim_core;
    a->promises = p->promises; a->pledged = p->pledged;
    a->nuv = p->nuv; a->uv_active = p->uv_active; a->uv_locked = p->uv_locked;
    for (int i = 0; i < APP_NUNVEIL; i++) a->uv[i] = p->uv[i];
    int li = 0; while (p->launch_arg[li] && li < 127) { a->launch_arg[li] = p->launch_arg[li]; li++; }
    a->launch_arg[li] = 0;
    a->parent = p->pid;
    a->pgid = p->pgid; a->sid = p->sid;
    a->ns_id  = p->ns_id;
    vfs_cwd_inherit(a);
    { int ci = 0; for (; p->cwd_path[ci] && ci < (int)sizeof a->cwd_path - 1; ci++) a->cwd_path[ci] = p->cwd_path[ci];
      a->cwd_path[ci] = 0; }
    app_fd_fork(a, p);
    a->seccomp_n = p->seccomp_n;
    for (int i = 0; i < p->seccomp_n && i < BPF_MAXINSN; i++) a->seccomp_prog[i] = p->seccomp_prog[i];
    { task_t *pt = task_self();
      a->fork_sig_blocked = pt ? pt->sig_blocked : 0; }

    a->fork_frame = *r;
    a->fork_frame.rax = 0;
    if (child_rsp) a->fork_frame.rsp = child_rsp;
    a->fork_frame.rflags |= 0x200;

    a->task = task_create_stack_suspended(fork_child_trampoline, a->cr3, a, 256 * 1024);
    if (a->task) ((task_t *)a->task)->sig_blocked = a->fork_sig_blocked;
    if (!a->task) {
        if (!a->cr3_borrowed) vmm_destroy_address_space(a->cr3);
        a->used = 0; return -1;
    }
    task_copy_fpu(a->task, p->task);
    { task_t *forker = task_self();
      task_copy_tls(a->task, forker ? forker : p->task); }
    task_cont(a->task);

    pend_push(a);
    if (share_vm) {
        int child_pid = a->pid;
        p->vfork_waiting = 1;
        __asm__ volatile("sti");
        while (p->vfork_waiting) {
            if (!app_pid_alive(child_pid)) break;
            task_sleep_ms(1);
        }
        p->vfork_waiting = 0;
        return child_pid;
    }
    return a->pid;
}

long app_fork_at(struct registers *r, uint64_t child_rsp) { return app_fork_common(r, child_rsp, 0); }

long app_vfork_at(struct registers *r, uint64_t child_rsp) { return app_fork_common(r, child_rsp, 1); }

void app_vfork_release(app_t *ap) {
    struct app *a = (struct app *)ap;
    if (!a || !a->vfork_parent) return;
    int ppid = a->vfork_parent;
    a->vfork_parent = 0;
    for (int i = 0; i < MAX_APPS; i++)
        if (apps[i].used && apps[i].pid == ppid) { apps[i].vfork_waiting = 0; return; }
}

long app_fork(struct registers *r) { return app_fork_at(r, 0); }

void app_task_forget_everywhere(void *t) {
    if (!t) return;
    app_futex_forget(t);
    mbox_forget_task(t);
    mqueue_forget_task(t);
    psem_forget_task(t);
    sysvsem_forget_task(t);
    unix_forget_task(t);
    {
        uint64_t uf = irq_save();
        if (g_uffd.monitor == (task_t *)t) { g_uffd.monitor = 0; g_uffd.monitor_waiting = 0; }
        irq_restore(uf);
    }
}

static int app_thr_room(struct app *a) {
    for (int i = 0; i < APP_MAXTHREAD; i++) {
        task_t *t = a->thr[i];
        if (!t || (t->state == TASK_DEAD && __atomic_load_n(&t->off_cpu, __ATOMIC_ACQUIRE))) return 1;
    }
    return 0;
}

static int app_thr_install(struct app *a, task_t *nt) {
    for (int i = 0; i < APP_MAXTHREAD; i++) {
        task_t *exp = 0;
        if (!a->thr[i] &&
            __atomic_compare_exchange_n(&a->thr[i], &exp, nt, 0, __ATOMIC_ACQ_REL, __ATOMIC_RELAXED))
            return i;
    }
    for (int i = 0; i < APP_MAXTHREAD; i++) {
        task_t *t = a->thr[i];
        if (!t || t == nt || t->state != TASK_DEAD) continue;
        if (!__atomic_load_n(&t->off_cpu, __ATOMIC_ACQUIRE)) continue;
        if (!__atomic_compare_exchange_n(&a->thr[i], &t, nt, 0, __ATOMIC_ACQ_REL, __ATOMIC_RELAXED))
            continue;
        app_task_forget_everywhere(t);
        task_free(t);
        return i;
    }
    return -1;
}

long app_clone(struct registers *r, uint64_t fn, uint64_t stack, uint64_t arg) {
    struct app *a = cur();
    if (!a || !r || !fn || !stack) return -1;
    struct registers *f = kmalloc(sizeof *f);
    if (!f) return -1;
    *f = *r;
    f->rip = fn; f->rsp = stack; f->rdi = arg; f->rax = 0;
    f->rflags |= 0x200;
    task_t *t = task_create_stack_suspended(thread_trampoline, a->cr3, a, 256 * 1024);
    if (!t) { kfree(f); return -1; }
    t->start_frame = f;
    if (app_thr_install(a, t) < 0) {
        t->start_frame = 0; kfree(f); task_cont(t);
        return -1;
    }
    task_cont(t);
    return t->id;
}

#define LXC_SETTLS          0x00080000
#define LXC_PARENT_SETTID   0x00100000
#define LXC_CHILD_CLEARTID  0x00200000
#define LXC_CHILD_SETTID    0x01000000
long app_clone_linux(struct registers *r, unsigned long flags, uint64_t stack,
                     uint64_t ptid, uint64_t ctid, uint64_t tls) {
    struct app *a = cur();
    if (!a || !r || !stack) return -1;
    if (!app_thr_room(a)) return -1;

    struct registers *f = kmalloc(sizeof *f);
    if (!f) return -1;
    *f = *r;
    f->rsp = stack;
    f->rax = 0;
    f->rflags |= 0x200;
    task_t *t = task_create_stack_suspended(thread_trampoline, a->cr3, a, 256 * 1024);
    if (!t) { kfree(f); return -1; }
    t->start_frame = f;
    t->fs_base = (flags & LXC_SETTLS) ? tls : task_fs_base();
    if (flags & LXC_CHILD_CLEARTID) t->clear_child_tid = ctid;
    if ((flags & LXC_CHILD_SETTID) && vmm_user_ok(ctid, 4)) *(volatile int *)ctid = t->id;
    if (app_thr_install(a, t) < 0) {
        t->clear_child_tid = 0; t->start_frame = 0; kfree(f); task_cont(t);
        return -1;
    }
    if ((flags & LXC_PARENT_SETTID) && vmm_user_ok(ptid, 4)) *(volatile int *)ptid = t->id;
    task_cont(t);
    return t->id;
}

int app_is_main_thread(void) {
    struct app *a = cur();
    return !a || !a->task || a->task == task_self();
}

void app_thread_exit(void) {
    app_futex_forget(task_self());
    uint64_t rp = task_robust();
    if (rp && vmm_user_ok(rp, sizeof(robust_t))) {
        robust_t *r = (robust_t *)rp;
        int n = r->n, tid = task_current_id();
        if (n < 0) n = 0;
        if (n > ROBUST_MAX) n = ROBUST_MAX;
        for (int i = 0; i < n; i++) {
            uint64_t fa = (uint64_t)r->held[i];
            if (!vmm_user_ok(fa, 4)) continue;
            volatile int *w = (volatile int *)fa;
            if ((*w & FUTEX_TID_MASK) == tid) {
                *w |= FUTEX_OWNER_DIED;
                app_futex(fa, FUTEX_WAKE, 1, -1);
            }
        }
    }
    uint64_t ct = task_self()->clear_child_tid;
    if (ct) {
        int mapped = vmm_user_ok(ct, 4) &&
                     vmm_translate(ct & ~(uint64_t)(PAGE_SIZE - 1)) != 0;
        if (mapped) { *(volatile int *)ct = 0; app_futex(ct, FUTEX_WAKE, 1, -1); }
        else {
            g_tidaddr_unmapped++;
            if (app_futex_wake_private(ct, 1))
                g_tidaddr_rescued++;
        }
    }
    task_exit();
}

long app_set_tid_address(uint64_t tidptr) {
    task_t *t = task_self(); if (!t) return -1;
    t->clear_child_tid = tidptr;
    return task_current_id();
}

int app_gettid(void) { return task_current_id(); }

long app_join(int tid) {
    struct app *a = cur();
    if (!a) return -1;
    int slot = -1;
    for (int i = 0; i < APP_MAXTHREAD; i++) if (a->thr[i] && a->thr[i]->id == tid) { slot = i; break; }
    if (slot < 0) return -1;
    task_t *t = a->thr[slot];
    __asm__ volatile("sti");
    while (t->state != TASK_DEAD || !__atomic_load_n(&t->off_cpu, __ATOMIC_ACQUIRE))
        task_sleep_ms(5);
    a->thr[slot] = 0;
    app_futex_forget(t);
    task_free(t);
    return 0;
}

long app_exec(struct registers *r, const char *name, const char *arg) {
    struct app *a = cur();
    if (!a || !r || !name) return -1;

    const void *elf = 0; const char *title = 0;
    for (int i = 0; i < NPROGS; i++) {
        const char *pa = progs[i].name, *pb = name; int eq = 1;
        while (*pa && *pb) { if (*pa++ != *pb++) { eq = 0; break; } }
        if (eq && !*pa && !*pb) { elf = progs[i].elf; title = progs[i].title; break; }
    }
    uint64_t img_sz = ~0ull;
    if (a->exec_img) { elf = a->exec_img; img_sz = a->exec_imgsz; title = name; }
    if (!elf) return -1;

    char exec_mappath[VFS_PATH_MAX];
    { int mi = 0; while (g_pend_mappath[mi] && mi < VFS_PATH_MAX - 1) { exec_mappath[mi] = g_pend_mappath[mi]; mi++; }
      exec_mappath[mi] = 0; }
    uint64_t exec_mapsize = g_pend_mapsize;
    void *exec_interp = g_pend_interp; unsigned long exec_interp_sz = g_pend_interp_sz;

    uint64_t new_cr3 = vmm_create_address_space();
    if (!new_cr3) return -1;
    vdso_map(new_cr3);

    uint64_t old_cr3 = a->cr3;
    app_msync(0, (uint64_t)-1);
    uint64_t flags;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(flags) :: "memory");
    uint64_t exec_prev_cr3 = task_cr3_borrow(new_cr3);

    elf_lazy_range_t lazy[4]; int nlazy = 0;
    int saved_nvma = a->nvma;
    short old_mfd[64]; int n_old_mfd = 0, lost_mfd = 0;
    for (int vi = 0; vi < a->nvma; vi++)
        if (a->vma[vi].len && a->vma[vi].mfd >= 0) {
            if (n_old_mfd < 64) old_mfd[n_old_mfd++] = a->vma[vi].mfd; else lost_mfd++;
        }
    uint64_t entry;
    if (exec_mappath[0]) {
        a->nvma = 0;
        entry = app_load_mapped(a, exec_mappath, elf, img_sz, exec_mapsize);
    } else {
        entry = elf_load(elf, img_sz, lazy, 4, &nlazy);
    }
    if (!entry) { a->nvma = saved_nvma; goto fail; }
    uint64_t prog_entry = entry, interp_base = 0;
    if (exec_interp) {
        uint64_t ie = elf_load_at(exec_interp, exec_interp_sz, ELF_INTERP_BASE);
        if (!ie) { a->nvma = saved_nvma; goto fail; }
        interp_base = ELF_INTERP_BASE;
        entry = ie;
    }
    for (int i = USTACK_PAGES - USTACK_EAGER; i < USTACK_PAGES; i++) {
        uint64_t frame = pmm_alloc_frame();
        if (!frame) goto fail;
        if (vmm_map(USTACK_BASE + (uint64_t)i * PAGE_SIZE, frame, PTE_WRITABLE | PTE_USER | PTE_NX) != 0) {
            pmm_free_frame(frame); goto fail;
        }
    }
    if (!vma_full(a)) {
        int vs12; VMA_NEW(a, vs12);
        a->vma[vs12].start = USTACK_BASE + PAGE_SIZE;
        a->vma[vs12].len   = (uint64_t)(USTACK_PAGES - 1 - USTACK_EAGER) * PAGE_SIZE;
        a->vma[vs12].sealed = 0; a->vma[vs12].uffd = 0;
        a->vma[vs12].file_backed = 0; a->vma[vs12].locked = 0; a->vma[vs12].huge = 0;
        a->vma[vs12].prot = VMA_PROT_READ | VMA_PROT_WRITE;

    }

    {   task_t *me = task_self();
        for (int i = 0; i < APP_MAXTHREAD; i++) {
            task_t *t = a->thr[i];
            if (t && t != me) { app_futex_forget(t); task_stop(t); }
        }
        if (a->task && a->task != me) { app_futex_forget(a->task); task_stop(a->task); }
        for (int spin = 0; spin < 2000; spin++) {
            int on = (a->task && a->task != me && task_is_on_cpu(a->task));
            for (int i = 0; i < APP_MAXTHREAD && !on; i++)
                if (a->thr[i] && a->thr[i] != me && task_is_on_cpu(a->thr[i])) on = 1;
            if (!on) break;
            task_sleep_ms(1);
        }
        if (a->task != me) {
            for (int i = 0; i < APP_MAXTHREAD; i++)
                if (a->thr[i] == me) { a->thr[i] = a->task; break; }
            a->task = me;
        }
        for (int i = 0; i < APP_MAXTHREAD; i++) {
            task_t *t = a->thr[i];
            if (!t || t == me || !app_task_reapable(t)) continue;
            app_task_forget_everywhere(t);
            app_task_release(t);
            a->thr[i] = 0;
        }
    }
    int was_borrowed = a->cr3_borrowed;
    a->cr3_borrowed = 0;
    for (int k = 0; k < n_old_mfd; k++) memfd_unref(old_mfd[k]);
    if (lost_mfd) kprintf("[exec] %d memfd mapping reference(s) beyond 64 could not be released\n", lost_mfd);
    if (!was_borrowed) vmm_destroy_address_space(old_cr3);
    a->cr3 = new_cr3; a->task->cr3 = new_cr3;
    if (was_borrowed) app_vfork_release((app_t *)a);
    a->entry = entry; a->ustack = USTACK_BASE + USTACK_PAGES * PAGE_SIZE;

    if (a->exec_argv) {
        uint64_t rsp = lx_spawn_stack_dyn(elf, elf_image_bias(elf), prog_entry, interp_base,
                                          a->ustack, USTACK_BASE + PAGE_SIZE,
                                          a->exec_argv, a->exec_envp);
        if (!rsp) {
            kprintf("[linuxabi] execve: could not build the initial stack -- the old image is gone, exiting\n");
            __asm__ volatile("push %0; popfq" : : "r"(flags) : "memory", "cc");
            app_sys_exit(127);
        }
        a->ustack = rsp;
    }

    a->heap_end = 0; a->mlock_future = 0;
    if (!exec_mappath[0]) a->nvma = 0;
    for (int li = 0; li < nlazy && !vma_full(a); li++) {
        int vs13; VMA_NEW(a, vs13);
        a->vma[vs13].start = lazy[li].start; a->vma[vs13].len = lazy[li].len;
        a->vma[vs13].sealed = 0; a->vma[vs13].uffd = 0;
        a->vma[vs13].file_backed = 0; a->vma[vs13].locked = 0; a->vma[vs13].huge = 0;

    }
    a->aslr_mmap_base = aslr_mmap_pick(); a->mmap_next = a->aslr_mmap_base;
    for (int i = 0; i < APP_NSIG; i++) a->sig_handler[i] = 0;
    a->pending_sigs = 0; a->sigfd_armed = 0; a->sigfd_mask = 0; a->alarm_interval = 0; a->alarm_next = 0;
    { task_t *th = task_self();
      if (th) { th->sig_in = 0; th->sig_pending = 0; th->sig_blocked = 0;
                th->sig_uctx = 0; th->sig_alt_base = 0; th->sig_alt_size = 0; } }
    a->sigq_n = 0;

    for (int i = 0; i < APP_NPTIMER; i++) a->ptimer[i].used = 0;
    if (a->gfx) { kfree(a->gfx); a->gfx = 0; a->gfx_w = a->gfx_h = 0; }
    int ti = 0; if (title) while (title[ti] && ti < 23) { a->titlebuf[ti] = title[ti]; ti++; }
    a->titlebuf[ti] = 0; a->title = a->titlebuf;
    int ei = 0; if (name) while (name[ei] && ei < (int)sizeof a->exe_path - 1) { a->exe_path[ei] = name[ei]; ei++; }
    a->exe_path[ei] = 0;
    int li = 0; if (arg) while (arg[li] && li < 127) { a->launch_arg[li] = arg[li]; li++; }
    a->launch_arg[li] = 0;
    for (int i = 0; i < APP_NFD; i++) if (a->fd[i].used && a->fd[i].cloexec) app_fd_close(i);
    grid_clear(a);

    r->r15 = r->r14 = r->r13 = r->r12 = r->r11 = r->r10 = r->r9 = r->r8 = 0;
    r->rbp = r->rdi = r->rsi = r->rdx = r->rcx = r->rbx = r->rax = 0;
    r->rip = entry; r->rsp = a->ustack; r->rflags = 0x202;
    r->cs = 0x1B; r->ss = 0x23;

    __asm__ volatile("push %0; popfq" : : "r"(flags) : "memory", "cc");
    return 0;

fail:
    task_cr3_return(exec_prev_cr3);
    __asm__ volatile("push %0; popfq" : : "r"(flags) : "memory", "cc");
    vmm_destroy_address_space(new_cr3);
    return -1;
}

#define RFLAGS_TF (1ull << 8)

long app_singlestep(struct registers *r, int n) {
    struct app *a = cur();
    if (!a || !r) return -1;
    if (n < 1) n = 1;
    if (n > APP_SSTEP_N) n = APP_SSTEP_N;
    a->sstep_n = 0;
    a->sstep_remaining = n;
    r->rflags |= RFLAGS_TF;
    return n;
}

static long app_trace_stop(int signo);

void app_singlestep_trap(struct registers *r) {
    struct app *a = cur();
    if (a && a->ptraced && a->trace_stepping) {
        if (r) r->rflags &= ~RFLAGS_TF;
        a->trace_stepping = 0;
        app_trace_stop(SIGTRAP);
        return;
    }
    if (!a || a->sstep_remaining <= 0) {
        if (r) r->rflags &= ~RFLAGS_TF;
        return;
    }
    if (a->sstep_n < APP_SSTEP_N) a->sstep_rips[a->sstep_n++] = r->rip;
    if (--a->sstep_remaining > 0) r->rflags |= RFLAGS_TF;
    else                          r->rflags &= ~RFLAGS_TF;
}

int app_sstep_get(app_t *a, uint64_t *out, int max) {
    if (!a || !out) return 0;
    int n = a->sstep_n; if (n > max) n = max;
    for (int i = 0; i < n; i++) out[i] = a->sstep_rips[i];
    return n;
}

long app_seccomp_arm(int nr) {
    struct app *a = cur();
    if (!a || nr < 0 || nr >= 128) return -1;
    a->sc_mask[nr >> 6] |= (1ull << (nr & 63));
    a->sc_armed = 1;
    return 0;
}
int app_seccomp_traps(app_t *a, uint64_t nr) {
    return a && a->sc_armed && nr < 128 && (a->sc_mask[nr >> 6] & (1ull << (nr & 63))) != 0;
}
long app_seccomp_notify(app_t *a, uint64_t nr, uint64_t b1, uint64_t b2, uint64_t b3, int *run_real) {
    uint64_t f = irq_save();
    a->sc_nr = nr; a->sc_a = b1; a->sc_b = b2; a->sc_c = b3;
    a->sc_run_real = 1; a->sc_retval = 0;
    a->sc_pending = 1;
    if (a->sc_sup) { task_wake((task_t *)a->sc_sup); a->sc_sup = 0; }
    irq_restore(f);
    task_block();
    *run_real = a->sc_run_real;
    return a->sc_retval;
}
long app_seccomp_wait(int childpid, uint64_t *ev) {
    struct app *c = app_by_pid(childpid);
    if (!c) return -1;
    uint64_t f = irq_save();
    if (!c->sc_pending) {
        c->sc_sup = (void *)task_self();
        irq_restore(f);
        task_block();
        f = irq_save();
        c->sc_sup = 0;
    }
    int pending = c->sc_pending;
    uint64_t nr = c->sc_nr, a1 = c->sc_a, a2 = c->sc_b, a3 = c->sc_c;
    irq_restore(f);
    if (!pending) return 0;
    ev[0] = nr; ev[1] = a1; ev[2] = a2; ev[3] = a3;
    return 1;
}
long app_seccomp_reply(int childpid, int run_real, long retval) {
    struct app *c = app_by_pid(childpid);
    if (!c) return -1;
    uint64_t f = irq_save();
    if (!c->sc_pending) { irq_restore(f); return -1; }
    c->sc_run_real = run_real; c->sc_retval = retval;
    c->sc_pending = 0;
    if (c->task) task_wake((task_t *)c->task);
    irq_restore(f);
    return 0;
}

static long app_trace_stop(int signo) {
    struct app *a = cur();
    uint64_t f = irq_save();
    a->trace_sig = signo;
    a->trace_stopped = 1;
    if (a->trace_sup) { task_wake((task_t *)a->trace_sup); a->trace_sup = 0; }
    irq_restore(f);
    task_block();
    a->trace_stopped = 0;
    return 0;
}

int app_trace_on_signal(app_t *a, int signo) {
    struct app *ap = (struct app *)a;
    if (!ap || !ap->ptraced) return 0;
    app_trace_stop(signo);
    return 1;
}

long app_ptrace(long req, int pid, uint64_t addr, uint64_t data) {
    struct app *me = cur();
    if (!me) return -1;
    if (req == PT_TRACEME) { me->ptraced = 1; return 0; }

    struct app *t = app_by_pid(pid);
    if (!t || t->parent != me->pid) return -1;

    if (req == PT_WAIT) {
        uint64_t f = irq_save();
        if (!t->trace_stopped) {
            t->trace_sup = (void *)task_self();
            irq_restore(f);
            task_block();
            f = irq_save();
            t->trace_sup = 0;
        }
        int stopped = t->trace_stopped, sig = t->trace_sig;
        irq_restore(f);
        return stopped ? sig : -1;
    }

    if (!t->ptraced || !t->trace_stopped) return -1;
    switch (req) {
    case PT_PEEKDATA: {
        uint64_t word = 0;
        if (app_process_vm_read(pid, addr, &word, sizeof word) != (long)sizeof word) return -1;
        return (long)word;
    }
    case PT_POKEDATA:
        return app_process_vm_write(pid, addr, &data, sizeof data) == (long)sizeof data ? 0 : -1;
    case PT_GETREGS: {
        struct registers *u = task_uframe((task_t *)t->task);
        if (!u || !vmm_user_ok(addr, sizeof *u)) return -1;
        __builtin_memcpy((void *)addr, u, sizeof *u);
        return 0;
    }
    case PT_SETREGS: {
        struct registers *u = task_uframe((task_t *)t->task);
        if (!u || !vmm_user_ok(addr, sizeof *u)) return -1;
        struct registers nw; __builtin_memcpy(&nw, (void *)addr, sizeof nw);
        nw.cs = u->cs; nw.ss = u->ss; nw.int_no = u->int_no; nw.err_code = u->err_code;
        nw.rflags = (nw.rflags & 0x0CD5ull) | 0x202ull;
        *u = nw;
        return 0;
    }
    case PT_CONT: {
        uint64_t f = irq_save();
        t->trace_stopped = 0;
        if (t->task) task_wake((task_t *)t->task);
        irq_restore(f);
        return 0;
    }
    case PT_SINGLESTEP: {
        struct registers *u = task_uframe((task_t *)t->task);
        if (!u) return -1;
        u->rflags |= RFLAGS_TF;
        t->trace_stepping = 1;
        uint64_t f = irq_save();
        t->trace_stopped = 0;
        if (t->task) task_wake((task_t *)t->task);
        irq_restore(f);
        return 0;
    }
    }
    return -1;
}

long app_execve_linux(struct registers *r, const char *path,
                      const char *const *argv, const char *const *envp) {
    if (!r || !path) return -1;
    if (lx_stage_interp(path) < 0) return -1;
    int exec_mapped = g_pend_mappath[0] != 0;

    struct statx xst;
    unsigned long CAP = (vfs_stat(path, &xst) == 0 && xst.stx_size) ? (unsigned long)xst.stx_size : (1u << 20);
    if (exec_mapped && CAP > 8192) CAP = 8192;
    if (CAP > (16u << 20)) { lx_drop_interp(); return -1; }
    uint8_t *buf = kmalloc(CAP);
    if (!buf) { lx_drop_interp(); return -1; }
    long n = exec_mapped ? vfs_pread(path, buf, CAP, 0) : vfs_read(path, buf, CAP);
    if (n <= 0) { kfree(buf); lx_drop_interp(); return -1; }

    struct app *me = cur();
    if (!me) { kfree(buf); lx_drop_interp(); return -1; }
    me->exec_img = buf; me->exec_imgsz = (uint64_t)n;
    me->exec_argv = argv; me->exec_envp = envp;
    long rc = app_exec(r, path, 0);
    me->exec_img = 0; me->exec_imgsz = 0; me->exec_argv = 0; me->exec_envp = 0;
    if (rc >= 0) me->lxabi = 1;
    lx_drop_interp();

    kfree(buf);
    return rc;
}

int app_spawn_linux_from_file_arg(const char *path, const char *arg) {
    int ai = 0; if (arg) while (arg[ai] && ai < 127) { g_pend_arg[ai] = arg[ai]; ai++; }
    g_pend_arg[ai] = 0; g_have_pend = 1;
    int rc = app_spawn_linux_from_file(path);
    if (rc < 0) g_have_pend = 0;
    return rc;
}

static int lx_stage_interp(const char *path) {
    g_pend_interp = 0; g_pend_interp_sz = 0;
    g_pend_mappath[0] = 0; g_pend_mapsize = 0;
    uint8_t hdr[2048];
    long hn = vfs_pread(path, hdr, sizeof hdr, 0);
    char interp[192];
    if (hn <= 64 || !elf_interp_path(hdr, (uint64_t)hn, interp, sizeof interp)) return 0;

    char ipath[256];
    { int k = 0; const char *pre = "/disk2";
      while (pre[k]) { ipath[k] = pre[k]; k++; }
      for (int j = 0; interp[j] && k < (int)sizeof ipath - 1; j++) ipath[k++] = interp[j];
      ipath[k] = 0; }
    struct statx ist;
    unsigned long isz = (vfs_stat(ipath, &ist) == 0 && ist.stx_size) ? (unsigned long)ist.stx_size : 0;
    if (!isz || isz > (16u << 20)) {
        kprintf("[linuxabi] %s needs interpreter %s (%s), which is missing\n", path, interp, ipath);
        return -1;
    }
    void *ib = kmalloc(isz);
    if (!ib) return -1;
    if (vfs_read(ipath, ib, isz) <= 0) { kfree(ib); return -1; }
    g_pend_interp = ib; g_pend_interp_sz = isz;

    struct statx mst;
    if (vfs_stat(path, &mst) == 0 && mst.stx_size) {
        int mi = 0; while (path[mi] && mi < VFS_PATH_MAX - 1) { g_pend_mappath[mi] = path[mi]; mi++; }
        g_pend_mappath[mi] = 0;
        g_pend_mapsize = (uint64_t)mst.stx_size;
    }
    kprintf("[linuxabi] %s is dynamically linked; loading %s\n", path, interp);
    return 1;
}

static void lx_drop_interp(void) {
    if (g_pend_interp) kfree(g_pend_interp);
    g_pend_interp = 0; g_pend_interp_sz = 0;
    g_pend_mappath[0] = 0; g_pend_mapsize = 0;
}

static char g_pend_lxcwd[VFS_PATH_MAX];
static char g_pend_lxcwd_set[VFS_PATH_MAX];
void app_set_next_cwd(const char *p) {
    int k = 0;
    if (p) while (p[k] && k < (int)sizeof g_pend_lxcwd_set - 1) { g_pend_lxcwd_set[k] = p[k]; k++; }
    g_pend_lxcwd_set[k] = 0;
}
static int lx_spawn_file(const char *path) {
    int i = 0; while (path[i] && i < (int)sizeof g_pend_lxpath - 1) { g_pend_lxpath[i] = path[i]; i++; }
    g_pend_lxpath[i] = 0;
    g_pend_lxcwd[0] = 0;
    if (g_pend_lxcwd_set[0]) {
        int k = 0; while (g_pend_lxcwd_set[k] && k < (int)sizeof g_pend_lxcwd - 1) { g_pend_lxcwd[k] = g_pend_lxcwd_set[k]; k++; }
        g_pend_lxcwd[k] = 0;
        g_pend_lxcwd_set[0] = 0;
    } else {
        struct app *rq = cur();
        if (rq && rq->cwd_path[0]) {
            int k = 0; while (rq->cwd_path[k] && k < (int)sizeof g_pend_lxcwd - 1) { g_pend_lxcwd[k] = rq->cwd_path[k]; k++; }
            g_pend_lxcwd[k] = 0;
        }
    }

    if (lx_stage_interp(path) < 0) return -1;

    g_pend_linux = 1;
    int rc = app_spawn_from_file(path);
    g_pend_linux = 0;
    g_pend_mappath[0] = 0;
    if (g_pend_interp) { kfree(g_pend_interp); g_pend_interp = 0; g_pend_interp_sz = 0; }
    return rc;
}

int app_spawn_linux_from_file(const char *path) {
    g_pend_lxargc = 0;
    return lx_spawn_file(path);
}

int app_spawn_linux_from_file_argv(const char *path, const char *const *args, int n) {
    if (n < 0) n = 0;
    if (n > LX_PEND_ARGS) n = LX_PEND_ARGS;
    for (int i = 0; i < n; i++) {
        int k = 0;
        if (args[i]) while (args[i][k] && k < LX_PEND_ARGLEN - 1) { g_pend_lxargs[i][k] = args[i][k]; k++; }
        g_pend_lxargs[i][k] = 0;
        if (args[i] && args[i][k])
            kprintf("[app] launch argv[%d] TRUNCATED at %d chars -- the program sees a short argument\n",
                    i + 1, LX_PEND_ARGLEN - 1);
    }
    g_pend_lxargc = n;
    int rc = lx_spawn_file(path);
    g_pend_lxargc = 0;
    return rc;
}

int app_run_linux_sync(const char *path, const char *const *args, int n, int timeout_ms) {
    unsigned long prev_maj = (unsigned long)-1, prev_min = (unsigned long)-1;
    int stall_told = 0;
    g_last_spawn_pid = 0;
    if (app_spawn_linux_from_file_argv(path, args, n) < 0 || !g_last_spawn_pid) {
        int used = 0, zomb = 0;
        uint64_t df = irq_save();
        for (int i = 0; i < MAX_APPS; i++) { if (apps[i].used) used++; if (apps[i].used && apps[i].zombie) zomb++; }
        irq_restore(df);
        kprintf("[runsync] %s WOULD NOT START: %d of %d process slots in use (%d zombie), "
                "free=%luK -- the probe never ran, so any marker it prints is missing for "
                "that reason and not because the thing it tests is broken\n",
                path, used, MAX_APPS, zomb, (unsigned long)(pmm_free_bytes() >> 10));
        return -1;
    }
    int pid = g_last_spawn_pid;
    for (int waited = 0; waited < timeout_ms; waited += 5) {
        uint64_t f = irq_save();
        struct app *found = 0;
        for (int i = 0; i < MAX_APPS; i++)
            if (apps[i].used && apps[i].pid == pid) { found = &apps[i]; break; }
        if (!found) { irq_restore(f); return 0; }
        if (found->exited || found->zombie) {
            int code = found->exit_code;
            irq_restore(f);
            if (!app_reap(found)) { task_sleep_ms(5); continue; }
            f = irq_save();
            if (found->used && found->pid == pid) { found->used = 0; found->zombie = 0; }
            irq_restore(f);
            return code;
        }
        irq_restore(f);
        for (int i = 0; i < MAX_APPS; i++)
            if (apps[i].used && apps[i].exited && !apps[i].zombie)
                app_reap(&apps[i]);
        task_sleep_ms(5);
        if ((waited % 60000) == 0 && waited) {
            int live = 0; unsigned long maj = 0, min = 0;
            for (int i = 0; i < MAX_APPS; i++)
                if (apps[i].used) { live++; maj += apps[i].majflt; min += apps[i].minflt; }
            kprintf("[runsync] t=%ds free=%luK apps=%d majflt=%lu minflt=%lu readahead=%lu\n", waited / 1000,
                    (unsigned long)(pmm_free_bytes() >> 10), live, maj, min, g_readahead_pages);
            if (maj == prev_maj && min == prev_min && !stall_told) {
                stall_told = 1;
                kprintf("[runsync] NOTHING has faulted in 60s -- every thread, and what it waits on:\n");
                for (int i = 0; i < MAX_APPS; i++) {
                    if (!apps[i].used) continue;
                    kprintf("[runsync]   pid %d '%s' exited=%d\n",
                            apps[i].pid, apps[i].title ? apps[i].title : "?", apps[i].exited);
                    app_dump_threads(apps[i].pid);
                }
                app_futex_dump();
                lx_trace_dump_last("the stall", 220);
            }
            prev_maj = maj; prev_min = min;
            for (int i = 0; i < MAX_APPS; i++) {
                if (!apps[i].used || !apps[i].task || apps[i].task->state != TASK_RUNNING) continue;
                struct registers *uf = task_uframe(apps[i].task);
                if (!uf) continue;
                uint64_t rip = uf->rip;
                const char *where = "(no mapping)"; uint64_t voff = 0;
                for (int v = 0; v < apps[i].nvma; v++)
                    if (rip >= apps[i].vma[v].start && rip < apps[i].vma[v].start + apps[i].vma[v].len) {
                        where = apps[i].vma[v].fidx >= 0 ? vma_path(&apps[i], v) : "(anon)";
                        voff = apps[i].vma[v].foff + (rip - apps[i].vma[v].start);
                        break;
                    }
                kprintf("[runsync]   pid %d RUNNING at rip=%lx in %s +%lx\n",
                        apps[i].pid, (unsigned long)rip, where, (unsigned long)voff);
            }
        }
    }
    {
        uint64_t f = irq_save();
        for (int i = 0; i < MAX_APPS; i++) {
            if (!apps[i].used) continue;
            kprintf("[runsync] pid %d '%s' state=%d wchan=%lx exited=%d zombie=%d\n",
                    apps[i].pid, apps[i].title ? apps[i].title : "?",
                    apps[i].task ? (int)apps[i].task->state : -1,
                    apps[i].task ? (unsigned long)apps[i].task->wchan : 0UL,
                    apps[i].exited, apps[i].zombie);
            for (int k = 0; k < APP_MAXTHREAD; k++)
                if (apps[i].thr[k])
                    kprintf("[runsync]   thread %d state=%d wchan=%lx wake_pending=%d\n",
                            apps[i].thr[k]->id, (int)apps[i].thr[k]->state,
                            (unsigned long)apps[i].thr[k]->wchan, apps[i].thr[k]->wake_pending);
        }
        irq_restore(f);
        app_futex_dump();
        lx_trace_dump_last("the sync run timing out", 32);
    }
    return -2;
}

int app_spawn_from_file(const char *path) {
    struct statx est;
    unsigned long ELFBUF = (vfs_stat(path, &est) == 0 && est.stx_size) ? (unsigned long)est.stx_size : (1u << 20);
    int mapped = g_pend_mappath[0] != 0;
    if (mapped && ELFBUF > 8192) ELFBUF = 8192;
    if (ELFBUF > (16u << 20)) return -1;
    uint8_t *buf = kmalloc(ELFBUF);
    if (!buf) return -1;
    long n = mapped ? vfs_pread(path, buf, ELFBUF, 0) : vfs_read(path, buf, ELFBUF);
    int rc = (n > 0 && app_spawn(buf, path, (uint64_t)n)) ? 0 : -1;
    kfree(buf);
    return rc;
}

int app_spawn_named(const char *name) {
    for (int i = 0; i < NPROGS; i++) {
        const char *a = progs[i].name, *b = name; int eq = 1;
        while (*a && *b) { if (*a++ != *b++) { eq = 0; break; } }
        if (eq && !*a && !*b) {
            if (app_spawn(progs[i].elf, progs[i].title, ~0ull)) return 0;
            kprintf("[app] '%s' failed to launch (no free slot, or out of memory loading it)\n", name);
            return -1;
        }
    }
    kprintf("[app] no such program: '%s'\n", name);
    return -1;
}

int app_spawn_named_arg(const char *name, const char *arg) {
    int ai = 0; if (arg) while (arg[ai] && ai < 127) { g_pend_arg[ai] = arg[ai]; ai++; }
    g_pend_arg[ai] = 0; g_have_pend = 1;
    int rc = app_spawn_named(name);
    if (rc < 0) g_have_pend = 0;
    return rc;
}

int app_getarg(char *out, int max) {
    struct app *a = cur();
    int n = 0;
    if (a) while (a->launch_arg[n] && n < max - 1) { out[n] = a->launch_arg[n]; n++; }
    if (max > 0) out[n] = 0;
    return n;
}

int app_list_names(char *buf, int max) {
    int n = 0;
    for (int i = 0; i < NPROGS; i++) {
        const char *s = progs[i].name;
        if (i && n + 1 < max) buf[n++] = ' ';
        while (*s && n + 1 < max) buf[n++] = *s++;
    }
    if (max > 0) buf[n] = 0;
    return n;
}

int app_pendq_selftest(void) {
    int fails = 0, checks = 0;
    int sh = pend_h, st = pend_t;
    static struct pendent save[MAX_APPS];
    for (int i = 0; i < MAX_APPS; i++) save[i] = pending[i];

    struct app *live = 0;
    for (int i = 0; i < MAX_APPS; i++) if (!apps[i].used) { live = &apps[i]; break; }
    if (!live) { kprintf("[pendqtest] FAIL no free app slot to test with\n"); return 1; }
    live->used = 1; live->pid = 31337; live->out_to = 0; live->exited = 0;

    pend_h = pend_t = 0;
    for (int i = 0; i < MAX_APPS - 1; i++) {
        pending[pend_h].a = 0; pending[pend_h].pid = 9000 + i;
        pend_h = (pend_h + 1) % MAX_APPS;
    }
    checks++;
    if (!pend_push(live)) {
        kprintf("[pendqtest] FAIL a live app was DROPPED by a queue full of EXITED processes"
                " -- this is the missing Shell window\n");
        fails++;
    } else kprintf("[pendqtest] ok   a live app is queued even when the ring is full of exited processes\n");

    checks++;
    { app_t *got = app_take_pending();
      if (got != (app_t *)live) { kprintf("[pendqtest] FAIL the queue returned a different app than the one pushed\n"); fails++; }
      else kprintf("[pendqtest] ok   ...and it is the app that comes back out\n"); }

    checks++;
    pend_h = pend_t = 0;
    for (int i = 0; i < MAX_APPS - 1; i++) {
        pending[pend_h].a = live; pending[pend_h].pid = live->pid;
        pend_h = (pend_h + 1) % MAX_APPS;
    }
    if (pend_push(live)) { kprintf("[pendqtest] FAIL a ring full of LIVE apps accepted another push\n"); fails++; }
    else kprintf("[pendqtest] ok   a ring full of LIVE apps refuses, and names the app it dropped\n");

    live->used = 0; live->pid = 0;
    for (int i = 0; i < MAX_APPS; i++) pending[i] = save[i];
    pend_h = sh; pend_t = st;
    kprintf("[pendqtest] %s (%d checks)\n",
            fails ? "PENDQSELFTEST FAILED" : "PENDQSELFTEST PASSED", checks);
    return fails;
}

app_t *app_take_pending(void) {
    while (pend_t != pend_h) {
        struct app *a = pending[pend_t].a;
        int pid = pending[pend_t].pid;
        pend_t = (pend_t + 1) % MAX_APPS;
        if (a && a->used && a->pid == pid) return a;
        kprintf("[app] the window queue dropped pid %d (slot %s, now pid %d)\n",
                pid, (a && a->used) ? "reused" : "free", a ? a->pid : 0);
    }
    return 0;
}

#define MAX_BROWSE 4
static char browse_q[MAX_BROWSE][160];
static int  bq_h, bq_t;

void app_browse(const char *url) {
    int n = (bq_h + 1) % MAX_BROWSE;
    if (n == bq_t) return;
    int i = 0; while (url[i] && i < 159) { browse_q[bq_h][i] = url[i]; i++; }
    browse_q[bq_h][i] = 0;
    bq_h = n;
}
int app_take_browse(char *out, int max) {
    if (bq_t == bq_h) return 0;
    const char *s = browse_q[bq_t]; int i = 0;
    while (s[i] && i < max - 1) { out[i] = s[i]; i++; }
    out[i] = 0;
    bq_t = (bq_t + 1) % MAX_BROWSE;
    return 1;
}
