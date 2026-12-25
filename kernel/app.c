#include "app.h"
#include "process.h"
#include "flock.h"
#include "drm.h"
#include "virtio_gpu.h"
#include "net.h"
#include "pty.h"
#include "bpf.h"
#include "task.h"
#include "smp.h"
#include "timer.h"
#include "interrupts.h"
#include "gdt.h"
#include "vmm.h"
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
#include "blockdev.h"
#include "kheap.h"
#include "swap.h"
#include "shm.h"
#include "syscall.h"
#include "rtc.h"
#include "robust.h"
#include "console.h"
#include "desktop.h"
#include <stdint.h>

int g_net_trace;
extern unsigned long g_net_calls;
struct app apps[MAX_APPS];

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
int app_oom_kill(void);

struct app;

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

int app_is_gfx(app_t *a) { return a && a->gfx != 0; }
const char *app_title(app_t *a) { return a->title; }
const char *app_cwd_str(app_t *a) { return (a && a->cwd_path[0]) ? a->cwd_path : "/"; }
const char *app_exe_str(app_t *a) { return (a && a->exe_path[0]) ? a->exe_path : "?"; }
const char *app_arg(app_t *a) { return a ? a->launch_arg : ""; }
void       *app_task(app_t *a) { return a ? (void *)a->task : 0; }
uint64_t    app_cr3(app_t *a) { return a ? a->cr3 : 0; }
uint64_t    app_heap_bytes(app_t *a) { return (a && a->heap_end) ? a->heap_end - UHEAP_BASE : 0; }
uint64_t    app_stack_bytes(void) { return (uint64_t)(USTACK_PAGES - 1) * PAGE_SIZE; }
int         app_proc_max(void) { return MAX_APPS; }
int         app_ppid(app_t *a)    { return a ? a->parent : 0; }
void        app_io_counts(app_t *a, uint64_t *rc, uint64_t *wc) { if (rc) *rc = a ? a->rchar : 0; if (wc) *wc = a ? a->wchar : 0; }
int         app_pgid_of(app_t *a) { return a ? a->pgid : 0; }
int         app_sid_of(app_t *a)  { return a ? a->sid : 0; }

static int maps_str(char *b, int p, int max, const char *s) {
    while (*s && p < max - 1) b[p++] = *s++;
    return p;
}

static int maps_dec(char *b, int p, int max, uint64_t v) {
    char t[24]; int n = 0;
    if (v == 0) t[n++] = '0';
    while (v) { t[n++] = (char)('0' + v % 10); v /= 10; }
    while (n > 0 && p < max - 1) b[p++] = t[--n];
    return p;
}

static struct app *cur(void) { return (struct app *)task_self()->proc; }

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

int app_alive(app_t *a) { return a && a->used && !a->exited; }

int app_slot_max(void) { return MAX_APPS; }
app_t *app_exited_slot(int i) {
    if (i < 0 || i >= MAX_APPS) return 0;
    struct app *a = &apps[i];
    if (!a->used || !a->exited || a->zombie) return 0;
    return (app_t *)a;
}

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
        want = app_pidfd_process(id); idtype = P_PID;
        if (want < 0) return -1;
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
        flock_release_pid(a->pid);
        pty_release_pid(a->pid);
        descriptors_end(a);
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
        mappings_end(a);
        if (!a->cr3_borrowed) vmm_destroy_address_space(a->cr3);
        a->cr3_borrowed = 0;
        a->cr3 = 0;
        if (a->gfx) { kfree(a->gfx); a->gfx = 0; }
        window_reset(a);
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

int app_dirty_clear(app_t *a) { int d = a->gdirty; a->gdirty = 0; return window_take_change(a) || d; }

#define SIGINT 2
void app_key(app_t *a, char c) {
    if ((unsigned char)c == 0x83) {
        if (!window_wants_signals(a)) c = 0x03;
        else if (app_tcgetpgrp()) { app_killpg(app_tcgetpgrp(), SIGINT); return; }
        else if (signals_handler(a, SIGINT)) { app_request_signal(a, SIGINT); return; }
    }
    window_press(a, c);
}

void app_arm_next_spawn(app_t *dest, int ppid) {
    g_pend_out_to = (struct app *)dest;
    g_pend_parent = ppid;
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
        int nsock = descriptors_streams(&apps[i]);
        if (!nsock) continue;
        told = 1;
        kprintf("[nettrace] pid %d has %d open socket(s) and has not touched one in 5s "
                "-- what it is doing instead:\n", apps[i].pid, nsock);
        lx_trace_dump_last("the quiet socket", 0);
        descriptors_report(apps[i].pid, "no network traffic for 5 s");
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

static void dump_user_site(struct app *a, task_t *t) {
    struct registers *uf = task_uframe(t);
    if (!uf || !uf->rip) return;
    uint64_t off = 0;
    char lib[DESCRIPTOR_PATH_SIZE];
    if (mappings_place(a, uf->rip, lib, &off) == 0) kprintf("[app]        at %s + %lx\n", lib, off);
    else     kprintf("[app]        at %lx (no file)\n", uf->rip);
    if (!uf->rsp) return;
    int shown = 0;
    for (int w = 0; w < 256 && shown < 4; w++) {
        uint64_t sp = uf->rsp + (uint64_t)w * 8;
        uint64_t ph = vmm_translate_in(a->cr3, sp);
        if (!ph) { if ((sp & 0xFFF) < 8) break; else continue; }
        uint64_t v = *(const volatile uint64_t *)hhdm(ph);
        if (v < 0x10000) continue;
        uint64_t o2 = 0;
        char l2[DESCRIPTOR_PATH_SIZE];
        if (mappings_place(a, v, l2, &o2) != 0) continue;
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

int g_futex_trace;
static int g_futex_traced;
#define FUTEX_NWAIT 256
static struct { uint64_t key; void *as; void *task; int used; uint64_t uaddr; int val; } g_futex[FUTEX_NWAIT];

static void futex_key_of(uint64_t uaddr, uint64_t *key, void **as) {
    struct app *a = cur();
    int shared = 0;
    if (a) shared = mappings_is_shared(uaddr);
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

void app_jail_next(uint32_t promises, const char *path) {
    g_jail_promises = promises;
    int i = 0; if (path) while (path[i] && i < 63) { g_jail_path[i] = path[i]; i++; }
    g_jail_path[i] = 0;
    g_pend_jail = 1;
}

void app_set_traced(app_t *a, int on) { struct app *ap = (struct app *)a; if (ap) ap->traced = on ? 1 : 0; }
int  app_is_traced(app_t *a)          { struct app *ap = (struct app *)a; return ap ? ap->traced : 0; }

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
int  app_get_rawkb(app_t *a) { return a && a->rawkb; }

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
    descriptors_end(a);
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

    int nmaps = app_vma_count((app_t *)a);
    const int REGMAX = 2 + nmaps;
    struct cd_reg { uint64_t va, len; };
    struct cd_reg *reg = (struct cd_reg *)kmalloc((uint64_t)REGMAX * sizeof *reg);
    if (!reg) return;
    int nreg = 0;
    uint64_t sp = r->rsp & ~(uint64_t)(PAGE_SIZE - 1);
    uint64_t stop = USTACK_BASE + (uint64_t)USTACK_PAGES * PAGE_SIZE;
    if (sp >= USTACK_BASE && sp < stop) { reg[nreg].va = sp; reg[nreg].len = stop - sp; nreg++; }
    if (a->heap_end > UHEAP_BASE) { reg[nreg].va = UHEAP_BASE; reg[nreg].len = a->heap_end - UHEAP_BASE; nreg++; }
    for (int i = 0; i < nmaps; i++) {
        int prot;
        if (app_vma_info((app_t *)a, i, &reg[nreg].va, &reg[nreg].len, &prot) == 0) nreg++;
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

    vfs_write("/tmp/core", buf, total);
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

static void app_trampoline(void) {
    task_finish_switch();
    struct app *a = cur();
    enter_user(a->entry, a->ustack);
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
            if (mappings_add_file(a, path, vstart, fend - vstart, fstart, fvalid, prot) != 0) { kprintf("[mapload] seg %d: no room for its mapping\n", i); return 0; }
        }
        if (mend > fend)
            if (mappings_add(a, fend, mend - fend, prot) != 0) return 0;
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
    descriptors_start(a, g_pend_linux);
    mappings_start(a);
    a->pid = app_new_pid();
    a->pgid = a->sid = a->pid;
    if (g_pend_out_to || g_pend_parent) {
        a->out_to = g_pend_out_to;
        if (g_pend_parent) a->parent = g_pend_parent;
        g_pend_out_to = 0; g_pend_parent = 0;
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
    signals_reset(a);
    window_reset(a);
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
    for (int li = 0; li < nlazy; li++)
        if (mappings_add(a, lazy[li].start, lazy[li].len, VMA_PROT_READ | VMA_PROT_WRITE) != 0) goto fail_in_space;

    for (int i = USTACK_PAGES - USTACK_EAGER; i < USTACK_PAGES; i++) {
        uint64_t frame = pmm_alloc_frame();
        if (!frame) goto fail_in_space;
        if (vmm_map(USTACK_BASE + (uint64_t)i * PAGE_SIZE, frame,
                    PTE_WRITABLE | PTE_USER | PTE_NX) != 0) {
            pmm_free_frame(frame);
            goto fail_in_space;
        }
    }
    if (mappings_add(a, USTACK_BASE + PAGE_SIZE, (uint64_t)(USTACK_PAGES - 1 - USTACK_EAGER) * PAGE_SIZE,
                     VMA_PROT_READ | VMA_PROT_WRITE) != 0)
        goto fail_in_space;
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

    mappings_choose_address(a);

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

static int app_slot(struct app *a) {
    long i = a - apps;
    return (i >= 0 && i < MAX_APPS) ? (int)i : -1;
}
int app_slot_of(app_t *a) { return a ? app_slot(a) : -1; }
int app_is_killed(app_t *a) { return a->kill; }

int app_current_pid(void) { struct app *a = cur(); return a ? a->pid : -1; }

void app_sync(void) { }

int app_seccomp_filter_install(const void *progv, int n) {
    struct app *a = cur(); if (!a) return -1;
    const struct bpf_insn *prog = (const struct bpf_insn *)progv;
    if (n <= 0 || n > BPF_MAXINSN || bpf_verify(prog, n) != 0) return -1;
    for (int i = 0; i < n; i++) a->seccomp_prog[i] = prog[i];
    a->seccomp_n = n;
    return 0;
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
int app_seccomp_filter_active(app_t *ap) { return ap && ((struct app *)ap)->seccomp_n > 0; }
long app_seccomp_filter_check(app_t *ap, uint64_t nr, uint64_t a0, uint64_t a1, uint64_t a2) {
    struct app *a = (struct app *)ap;
    struct bpf_ctx ctx = { (uint32_t)nr, (uint32_t)a0, (uint32_t)a1, (uint32_t)a2, 0 };
    return bpf_run_prog(a->seccomp_prog, a->seccomp_n, &ctx);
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
    a->pid = app_new_pid();
    int ti = 0; const char *pt = p->title ? p->title : "app";
    while (pt[ti] && ti < 16) { a->titlebuf[ti] = pt[ti]; ti++; }
    const char *sfx = " (fork)"; for (int s = 0; sfx[s] && ti < 23; s++) a->titlebuf[ti++] = sfx[s];
    a->titlebuf[ti] = 0; a->title = a->titlebuf;
    window_reset(a);

    a->cr3 = vmm_create_address_space();
    if (!a->cr3) { a->used = 0; return -1; }
    if (mappings_fork(a, p) != 0 || descriptors_fork(a, p) != 0) { vmm_destroy_address_space(a->cr3); a->used = 0; return -1; }
    if (share_vm) a->vfork_parent = p->pid;

    a->entry = p->entry; a->ustack = p->ustack; a->heap_end = p->heap_end;
    signals_fork(a, p);
    a->lxabi = p->lxabi;
    window_take_color(a, p);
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
        descriptors_end(a);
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
    mappings_begin_exec(a);
    uint64_t flags;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(flags) :: "memory");
    uint64_t exec_prev_cr3 = task_cr3_borrow(new_cr3);

    elf_lazy_range_t lazy[4]; int nlazy = 0;
    uint64_t entry;
    if (exec_mappath[0]) {
        entry = app_load_mapped(a, exec_mappath, elf, img_sz, exec_mapsize);
    } else {
        entry = elf_load(elf, img_sz, lazy, 4, &nlazy);
    }
    if (!entry) goto fail;
    uint64_t prog_entry = entry, interp_base = 0;
    if (exec_interp) {
        uint64_t ie = elf_load_at(exec_interp, exec_interp_sz, ELF_INTERP_BASE);
        if (!ie) goto fail;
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
    for (int li = 0; li < nlazy; li++)
        if (mappings_add(a, lazy[li].start, lazy[li].len, VMA_PROT_READ | VMA_PROT_WRITE) != 0) goto fail;
    if (mappings_add(a, USTACK_BASE + PAGE_SIZE, (uint64_t)(USTACK_PAGES - 1 - USTACK_EAGER) * PAGE_SIZE,
                     VMA_PROT_READ | VMA_PROT_WRITE) != 0)
        goto fail;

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

    a->heap_end = 0;
    mappings_finish_exec(a, 1);
    mappings_choose_address(a);
    signals_reset(a);
    signals_reset_task();
    if (a->gfx) { kfree(a->gfx); a->gfx = 0; a->gfx_w = a->gfx_h = 0; }
    int ti = 0; if (title) while (title[ti] && ti < 23) { a->titlebuf[ti] = title[ti]; ti++; }
    a->titlebuf[ti] = 0; a->title = a->titlebuf;
    int ei = 0; if (name) while (name[ei] && ei < (int)sizeof a->exe_path - 1) { a->exe_path[ei] = name[ei]; ei++; }
    a->exe_path[ei] = 0;
    int li = 0; if (arg) while (arg[li] && li < 127) { a->launch_arg[li] = arg[li]; li++; }
    a->launch_arg[li] = 0;
    descriptors_exec(a);

    r->r15 = r->r14 = r->r13 = r->r12 = r->r11 = r->r10 = r->r9 = r->r8 = 0;
    r->rbp = r->rdi = r->rsi = r->rdx = r->rcx = r->rbx = r->rax = 0;
    r->rip = entry; r->rsp = a->ustack; r->rflags = 0x202;
    r->cs = 0x1B; r->ss = 0x23;

    __asm__ volatile("push %0; popfq" : : "r"(flags) : "memory", "cc");
    window_clear(a);
    return 0;

fail:
    task_cr3_return(exec_prev_cr3);
    __asm__ volatile("push %0; popfq" : : "r"(flags) : "memory", "cc");
    mappings_finish_exec(a, 0);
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
            kprintf("[runsync] t=%ds free=%luK apps=%d majflt=%lu minflt=%lu\n", waited / 1000,
                    (unsigned long)(pmm_free_bytes() >> 10), live, maj, min);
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
                const char *where = "(no file)"; uint64_t voff = 0;
                char path[DESCRIPTOR_PATH_SIZE];
                if (mappings_place(&apps[i], rip, path, &voff) == 0) where = path;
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
