#include "console.h"
#include "desktop.h"
#include "wayland.h"
#include "fb.h"
#include "speaker.h"
#include "font.h"
#include "mouse.h"
#include "usb.h"
#include "usb_kbd.h"
#include "kheap.h"
#include "keyboard.h"
#include "timer.h"
#include "app.h"
#include "acpi.h"
#include "net.h"
#include "vfs.h"
#include "rtc.h"
#include "image.h"
#include "string.h"
#include "pmm.h"
#include "task.h"
#include <stddef.h>
#include <stdint.h>

#define MAX_WINDOWS 16
#define TITLEBAR_H  26
#define TASKBAR_H   34
#define GRIP        16

enum { KIND_PLAIN, KIND_WELCOME, KIND_FILES, KIND_APP, KIND_CLOCK, KIND_ABOUT,
       KIND_SYSMON, KIND_POWEROFF, KIND_REBOOT,
       KIND_WAYLAND };

#define THEME_VOID        0x050208
#define THEME_PANEL       0x120A1F
#define THEME_PANEL_TITLE 0x1A0F2E
#define THEME_MAGENTA     0xFF2BD6
#define THEME_CYAN        0x2BE8FF
#define THEME_VIOLET      0x8B2BFF
#define THEME_GREEN       0x39FF88
#define THEME_AMBER       0xFFB02B
#define THEME_RED         0xFF2050
#define THEME_TEXT        0xD6F6FF
#define THEME_TEXT_DIM    0x7A6A99
#define THEME_BORDER_DIM  0x3A2255
#define THEME_SELECT      0x3A1030

typedef struct {
    int x, y, w, h;
    uint32_t body;
    const char *title;
    int kind;
    void *app;
    int maximized;
    int sx, sy, sw, sh;
    int fsel;
    int fconfirm;
    int editing;
    char editbuf[16];
    int editlen;
    int minimized;
    char fcwd[128];
} window_t;

static window_t windows[MAX_WINDOWS];

#define WS_N 4
#define WS_PILL_W (WS_N * 16 + 8)
static int chips_right_bound(void);
static window_t ws_store[WS_N][MAX_WINDOWS];
static int      ws_count[WS_N];
static int      cur_ws;
static int win_count;
static uint32_t *backbuffer;
static uint32_t *scenebuf;
static int screen_w, screen_h;
static int spawn_n, menu_open, menu_sel;
static int help_open;
static int sw_open, sw_sel;
static int alt_down, shift_down, super_down, ctrl_down, sw_alt;
static int super_used;

static void remove_window(int idx);
static int close_focused_window(void) {
    if (win_count <= 0) return 0;
    int fi = win_count - 1;
    if (windows[fi].kind == KIND_APP && windows[fi].app)
        app_request_kill((app_t *)windows[fi].app);
    else
        remove_window(fi);
    return 1;
}
static int ctx_open, ctx_x, ctx_y, ctx_win;
static int ctx_kind;
static void close_overlays(void) { menu_open = help_open = sw_open = ctx_open = 0; }
static int start_x = 8, start_y, start_w = 110, start_h = 24;

struct menu_item { const char *label; int kind; const char *prog; };
static const struct menu_item menu[] = {
    { "Browser", KIND_APP, "webview" },
    { "Shell", KIND_APP, "shell" },
    { "Clock", KIND_APP, "clock" }, { "Analog Clock", KIND_APP, "aclock" }, { "Calc", KIND_APP, "calc" },
    { "Spreadsheet", KIND_APP, "sheet" },
    { "Graphing Calc", KIND_APP, "plot" },
    { "Paint (gfx)", KIND_APP, "gpaint" },
    { "JSON Viewer", KIND_APP, "gjson" },
    { "Regex Tester", KIND_APP, "gregex" },
    { "Diff Viewer", KIND_APP, "gdiff" },
    { "Archive Browser", KIND_APP, "garc" },
    { "Hash / Checksum", KIND_APP, "ghash" },
    { "System Monitor", KIND_APP, "sysgraph" },
    { "Task Manager", KIND_APP, "taskman" },
    { "Calendar (gfx)", KIND_APP, "gcal" },
    { "Gauges", KIND_APP, "gauges" },
    { "Stopwatch", KIND_APP, "gsw" },
    { "Binary Clock", KIND_APP, "bclock" },
    { "Char Map", KIND_APP, "gfont" },
    { "Countdown", KIND_APP, "gtimer" },
    { "Image Viewer", KIND_APP, "imgview" },
    { "Calculator", KIND_APP, "gcalc" },
    { "Colour Picker", KIND_APP, "gcolor" },
    { "Fireworks", KIND_APP, "gfire" },
    { "Metronome", KIND_APP, "gmetro" },
    { "Unit Convert", KIND_APP, "gconv" },
    { "Base Convert", KIND_APP, "gbase" },
    { "Password Gen", KIND_APP, "gpass" },
    { "Clipboard", KIND_APP, "gclip" },
    { "To-Do", KIND_APP, "gtodo" },
    { "Sequencer", KIND_APP, "gseq" },
    { "Snake", KIND_APP, "snake" }, { "Editor", KIND_APP, "editor" },
    { "2048", KIND_APP, "2048" }, { "Life", KIND_APP, "life" }, { "Mines", KIND_APP, "mines" },
    { "Tetris", KIND_APP, "tetris" }, { "Breakout", KIND_APP, "breakout" },
    { "Sudoku", KIND_APP, "sudoku" }, { "Maze", KIND_APP, "maze" }, { "Mandelbrot", KIND_APP, "mandel" },
    { "Hangman", KIND_APP, "hangman" }, { "Adventure", KIND_APP, "adv" },
    { "Tic-Tac-Toe", KIND_APP, "ttt" }, { "Blackjack", KIND_APP, "bj" }, { "Typing", KIND_APP, "typing" },
    { "Simon", KIND_APP, "simon" }, { "Connect 4", KIND_APP, "c4" },
    { "Wordle", KIND_APP, "wordle" },
    { "Graphics Demo", KIND_APP, "gfxdemo" },
    { "3D Engine", KIND_APP, "scene3d" },
    { "Terrain", KIND_APP, "terrain" },
    { "Demoscene", KIND_APP, "demoscene" },
    { "DOOM", KIND_APP, "doom" },
    { "Quake", KIND_APP, "quake" },
    { "NES", KIND_APP, "nes" },
    { "Reversi", KIND_APP, "reversi" },
    { "Lights Out", KIND_APP, "lights" },
    { "15 Puzzle", KIND_APP, "fifteen" },
    { "Mastermind", KIND_APP, "mastermind" },
    { "Pong", KIND_APP, "pong" },
    { "Half-Life", KIND_APP, "halflife" },
    { "Memory", KIND_APP, "memory" },
    { "Sokoban", KIND_APP, "sokoban" },
    { "Battleship", KIND_APP, "battleship" },
    { "Pig", KIND_APP, "pig" },
    { "Raycaster", KIND_APP, "raycast" },
    { "Tron", KIND_APP, "tron" },
    { "Space Invaders", KIND_APP, "spaceinv" },
    { "Asteroids", KIND_APP, "asteroids" },
    { "Flappy", KIND_APP, "flappy" },
    { "Game Boy", KIND_APP, "gb" },
    { "Lunar Lander", KIND_APP, "lander" },
    { "Yahtzee", KIND_APP, "yahtzee" },
    { "Checkers", KIND_APP, "checkers" },
    { "Gomoku", KIND_APP, "gomoku" },
    { "Frogger", KIND_APP, "frogger" },
    { "Chess", KIND_APP, "chess" },
    { "Video Poker", KIND_APP, "vpoker" },
    { "Mancala", KIND_APP, "mancala" },
    { "Dots and Boxes", KIND_APP, "dotsbox" },
    { "Missile Command", KIND_APP, "missile" },
    { "Pac-Man", KIND_APP, "pacman" },
    { "Solitaire", KIND_APP, "solitaire" },
    { "Gems", KIND_APP, "gems" },
    { "Columns", KIND_APP, "columns" },
    { "FreeCell", KIND_APP, "freecell" },
    { "Spider", KIND_APP, "spider" },
    { "Paint", KIND_APP, "paint" }, { "Piano", KIND_APP, "piano" }, { "Jukebox", KIND_APP, "jukebox" },
    { "Matrix", KIND_APP, "matrix" }, { "Calendar", KIND_APP, "calendar" },
    { "Timer", KIND_APP, "timer" },
    { "Sandbox", KIND_APP, "sandbox" },
    { "Forth", KIND_APP, "forth" },
    { "Hex Edit", KIND_APP, "hexedit" },
    { "System Info", KIND_SYSMON, 0 },
    { "Files", KIND_FILES, 0 }, { "Welcome", KIND_WELCOME, 0 },
    { "About", KIND_ABOUT, 0 },
    { "Restart", KIND_REBOOT, 0 }, { "Shut Down", KIND_POWEROFF, 0 },
};
#define MENU_N      (int)(sizeof(menu) / sizeof(menu[0]))
#define MENU_W      150
#define MENU_ITEM_H 24
#define MENU_COLS   5
#define MENU_PERCOL ((MENU_N + MENU_COLS - 1) / MENU_COLS)
#define TB_CHIPW    124
#define TB_CHIPGAP  6
#define TB_CHIPX0   (start_x + start_w + 10)
#define CTX_ROWS    5
#define CTX_W       128
#define CTX_DESK_ROWS 3
#define CTX_DESK_W  160
#define CTX_ROW_H   22

static void draw_text(int x, int y, const char *s, uint32_t fg) {
    for (int i = 0; s[i]; i++)
        fb_glyph_fg(x + i * font_width, y, s[i], fg);
}
static int ext_is(const char *x, const char *s) {
    int i = 0; for (; x[i] && s[i]; i++) if (x[i] != s[i]) return 0;
    return x[i] == 0 && s[i] == 0;
}
enum { FK_TEXT, FK_IMAGE, FK_CODE, FK_ARCHIVE, FK_AUDIO, FK_EXEC, FK_ROM };
static int file_kind(const char *name) {
    int dot = -1; for (int i = 0; name[i]; i++) if (name[i] == '.') dot = i;
    if (dot < 0) return FK_TEXT;
    const char *x = name + dot + 1;
    if (ext_is(x,"SVG")||ext_is(x,"PNG")||ext_is(x,"BMP")||ext_is(x,"GIF")||ext_is(x,"JPG")||ext_is(x,"JPE")) return FK_IMAGE;
    if (ext_is(x,"C")||ext_is(x,"H")||ext_is(x,"JS"))                       return FK_CODE;
    if (ext_is(x,"GZ")||ext_is(x,"TAR")||ext_is(x,"TGZ")||ext_is(x,"ZIP"))  return FK_ARCHIVE;
    if (ext_is(x,"WAV"))                                                    return FK_AUDIO;
    if (ext_is(x,"ELF")||ext_is(x,"SH"))                                    return FK_EXEC;
    if (ext_is(x,"NES")||ext_is(x,"GB"))                                    return FK_ROM;
    return FK_TEXT;
}
static uint32_t file_color(const char *name) {
    switch (file_kind(name)) {
    case FK_IMAGE:   return THEME_VIOLET;
    case FK_CODE:    return THEME_AMBER;
    case FK_ARCHIVE: return THEME_RED;
    case FK_AUDIO:   return THEME_CYAN;
    case FK_EXEC:    return THEME_GREEN;
    case FK_ROM:     return THEME_MAGENTA;
    default:         return THEME_TEXT_DIM;
    }
}
static void box(int x, int y, int w, int h, uint32_t c) {
    fb_fill_rect(x, y, w, 1, c); fb_fill_rect(x, y + h - 1, w, 1, c);
    fb_fill_rect(x, y, 1, h, c); fb_fill_rect(x + w - 1, y, 1, h, c);
}
static void draw_file_icon(int x, int y, int isdir, const char *name);

static uint32_t lerp(uint32_t a, uint32_t b, int n, int d) {
    if (d <= 0) d = 1;
    int ar=(a>>16)&0xFF, ag=(a>>8)&0xFF, ab=a&0xFF;
    int br=(b>>16)&0xFF, bg=(b>>8)&0xFF, bb=b&0xFF;
    int r=ar+(br-ar)*n/d, g=ag+(bg-ag)*n/d, bl=ab+(bb-ab)*n/d;
    return (uint32_t)(r<<16 | g<<8 | bl);
}
static void vgrad(int x, int y, int w, int h, uint32_t top, uint32_t bot) {
    for (int j = 0; j < h; j++)
        fb_fill_rect(x, y + j, w, 1, lerp(top, bot, j, h - 1));
}
static void stroke_rect(int x, int y, int w, int h, int thick, uint32_t c) {
    fb_fill_rect(x, y, w, thick, c);
    fb_fill_rect(x, y + h - thick, w, thick, c);
    fb_fill_rect(x, y, thick, h, c);
    fb_fill_rect(x + w - thick, y, thick, h, c);
}
static void glow_border(int x, int y, int w, int h, uint32_t bright, uint32_t dim) {
    stroke_rect(x - 1, y - 1, w + 2, h + 2, 1, dim);
    stroke_rect(x, y, w, h, 2, bright);
}
static void hud_corners(int x, int y, int w, int h, int len, uint32_t c) {
    fb_fill_rect(x, y, len, 1, c);                     fb_fill_rect(x, y, 1, len, c);
    fb_fill_rect(x + w - len, y, len, 1, c);           fb_fill_rect(x + w - 1, y, 1, len, c);
    fb_fill_rect(x, y + h - 1, len, 1, c);             fb_fill_rect(x, y + h - len, 1, len, c);
    fb_fill_rect(x + w - len, y + h - 1, len, 1, c);   fb_fill_rect(x + w - 1, y + h - len, 1, len, c);
}
static void dither_rect(int x, int y, int w, int h, uint32_t a, uint32_t b) {
    for (int dy = 0; dy < h; dy++)
        for (int dx = 0; dx < w; dx++)
            fb_pixel(x + dx, y + dy, ((x + dx + y + dy) & 1) ? a : b);
}

#define WP_TOP 0x050208
#define WP_BOT 0x03010A

static int wp_h;
static uint32_t *wallpaper_bmp;
static volatile int wallpaper_repaint;
static volatile int wallpaper_lock;
static inline uint64_t wp_irq_save(void) {
    uint64_t f;
    __asm__ volatile("pushfq; pop %0; cli" : "=r"(f) :: "memory");
    while (__atomic_exchange_n(&wallpaper_lock, 1, __ATOMIC_ACQUIRE)) __asm__ volatile("pause");
    return f;
}
static inline void wp_irq_restore(uint64_t f) {
    __atomic_store_n(&wallpaper_lock, 0, __ATOMIC_RELEASE);
    __asm__ volatile("push %0; popfq" : : "r"(f) : "memory", "cc");
}
uint32_t desktop_wallpaper_sample(int x, int y) {
    if (x < 0 || y < 0 || x >= screen_w || y >= screen_h) return THEME_VOID;
    uint64_t f = wp_irq_save();
    uint32_t px = wallpaper_bmp ? wallpaper_bmp[(size_t)y * screen_w + x] : 0;
    int have = wallpaper_bmp != 0;
    wp_irq_restore(f);
    return have ? px : THEME_VOID;
}
static void u2(uint64_t v, char *o) { o[0]='0'+(v/10)%10; o[1]='0'+v%10; o[2]=0; }
static int lc_ascii(int c) { return (c >= 'A' && c <= 'Z') ? c + 32 : c; }
static int clk_pill_w(void) { return 20 * font_width + 26; }
static int unum(uint64_t v, char *o) {
    char t[24]; int i = 0;
    if (!v) t[i++] = '0';
    while (v) { t[i++] = (char)('0' + v % 10); v /= 10; }
    int j = 0; while (i) o[j++] = t[--i];
    o[j] = 0; return j;
}

static int gfx_scale(int gw, int gh);
static void win_min(const window_t *w, int *mw, int *mh) {
    if (w->kind == KIND_APP) {
        uint32_t *cb; int gw, gh;
        if (w->app && app_gfx_get((app_t *)w->app, &cb, &gw, &gh)) {
            int s = gfx_scale(gw, gh);
            *mw = gw * s + 14; *mh = gh * s + TITLEBAR_H + 14;
        } else {
            *mw = 24 * font_width + 14; *mh = 6 * font_height + TITLEBAR_H + 14;
        }
    } else if (w->kind == KIND_SYSMON)  { *mw = 320; *mh = 272; }
    else if (w->kind == KIND_WELCOME) { *mw = 360; *mh = 290; }
    else if (w->kind == KIND_ABOUT)   { *mw = 300; *mh = 196; }
    else { *mw = 170; *mh = 110; }
}

static int gfx_scale(int gw, int gh) {
    int s = 1;
    while ((s + 1) * gw <= 700 && (s + 1) * gh <= 520) s++;
    return s;
}

static int g_fsort;
static int fl_isdir(const vfs_dirent *d) { int n = 0; while (d->name[n]) n++; return n > 0 && d->name[n-1] == '/'; }
static int fl_cmp(const vfs_dirent *a, const vfs_dirent *b) {
    int ad = fl_isdir(a), bd = fl_isdir(b);
    if (ad != bd) return bd - ad;
    if (g_fsort == 1) return (a->size < b->size) - (a->size > b->size);
    if (g_fsort == 2) { unsigned long ak = ((unsigned long)a->date << 16) | a->time, bk = ((unsigned long)b->date << 16) | b->time;
                        return (ak < bk) - (ak > bk); }
    for (int i = 0; ; i++) { unsigned char ca = a->name[i], cb = b->name[i]; if (ca != cb) return (int)ca - (int)cb; if (!ca) return 0; }
}
static int flist(const char *path, vfs_dirent *e, int max) {
    int n = vfs_list_path(path, e, max);
    if (n < 0) n = 0;
    for (int i = 1; i < n; i++) { vfs_dirent t = e[i]; int j = i - 1;
        while (j >= 0 && fl_cmp(&e[j], &t) > 0) { e[j + 1] = e[j]; j--; }
        e[j + 1] = t;
    }
    return n;
}
static int path_eq(const char *a, const char *b) { int i = 0; for (; a[i] && b[i]; i++) if (a[i] != b[i]) return 0; return a[i] == b[i]; }
static void files_abspath(const window_t *w, const char *name, char *out, int max) {
    int p = 0; const char *d = w->fcwd[0] ? w->fcwd : "/";
    for (int i = 0; d[i] && p < max - 1; i++) out[p++] = d[i];
    if (p > 0 && out[p-1] != '/' && p < max - 1) out[p++] = '/';
    for (int i = 0; name[i] && p < max - 1; i++) out[p++] = name[i];
    out[p] = 0;
}
static void fcwd_descend(window_t *w, const char *dir) {
    char nw[128]; files_abspath(w, dir, nw, sizeof nw);
    int i = 0; for (; nw[i] && i < 127; i++) w->fcwd[i] = nw[i]; w->fcwd[i] = 0;
}
static void fcwd_ascend(window_t *w) {
    if (!w->fcwd[0]) return;
    int len = 0; while (w->fcwd[len]) len++;
    if (len > 0 && w->fcwd[len-1] == '/') len--;
    while (len > 0 && w->fcwd[len-1] != '/') len--;
    if (len <= 1) w->fcwd[0] = 0;
    else w->fcwd[len-1] = 0;
}
static char files_clip[160];
static int  files_clip_move;
static int files_copy(const char *src, const char *dst) {
    unsigned long cap = 4UL << 20;
    char *kb = kmalloc(cap);
    if (!kb) return -1;
    long n = vfs_read(src, kb, cap);
    long w = (n >= 0) ? vfs_write(dst, kb, (unsigned long)n) : -1;
    kfree(kb);
    return (w >= 0) ? 0 : -1;
}

static vfs_dirent g_files_cache[256];
static int g_files_cache_n;
static uint64_t g_files_cache_at;
static char g_files_cache_path[128];
static int files_list_cached(const char *path, vfs_dirent **out, int force) {
    uint64_t now = timer_ms();
    if (force || !path_eq(g_files_cache_path, path) || !g_files_cache_at || now - g_files_cache_at >= 1000) {
        g_files_cache_n = flist(path, g_files_cache, 256);
        g_files_cache_at = now;
        int i = 0; for (; path[i] && i < 127; i++) g_files_cache_path[i] = path[i]; g_files_cache_path[i] = 0;
    }
    *out = g_files_cache;
    return g_files_cache_n;
}
#define FCWD(w) ((w)->fcwd[0] ? (w)->fcwd : "/")

static void draw_content(const window_t *w, int focused) {
    int bx = w->x + 8, by = w->y + TITLEBAR_H + 8;
    switch (w->kind) {
    case KIND_WELCOME: {
        const char *L[] = { "Welcome to OS-DEV!", "",
            "A from-scratch x86_64 OS: kernel, FAT32",
            "disk, desktop and apps, all hand-built.", "",
            "Open the Apps menu (F9) and try:",
            "- Browser: the real web over HTTPS + JS",
            "- Shell: scriptable (functions, loops, $())",
            "- Editor: undo/redo, find & replace",
            "- Clock, Calc, Images, Fireworks +", "",
            "Drag the title bar or corner to move.",
            "F9 = Apps menu     F1 = all shortcuts" };
        for (unsigned i = 0; i < sizeof(L)/sizeof(L[0]); i++) {
            const char *s = L[i];
            if (s[0] == '-' && s[1] == ' ') {
                int colon = -1; for (int k = 0; s[k]; k++) if (s[k] == ':') { colon = k; break; }
                if (colon > 0) {
                    char seg[48]; int p = 0; for (int k = 0; k <= colon && p < 47; k++) seg[p++] = s[k]; seg[p] = 0;
                    draw_text(bx, by + i*18, seg, THEME_GREEN);
                    draw_text(bx + (colon + 1)*font_width, by + i*18, s + colon + 1, THEME_TEXT_DIM);
                    continue;
                }
            }
            uint32_t col = (i == 0) ? THEME_CYAN
                         : (s[0] == 'F' && s[1] == '9') ? THEME_TEXT_DIM
                         : THEME_TEXT;
            draw_text(bx, by + i*18, s, col);
        }
        fb_fill_rect(bx, by + 16, w->w - 24, 1, THEME_BORDER_DIM);
        break;
    }
    case KIND_FILES: {
        vfs_dirent *e; int n = files_list_cached(FCWD(w), &e, 0);
        if (w->editing) {
            char pr[48]; int p = 0;
            const char *a = w->editing == 1 ? "Rename to: " : "New folder: ";
            while (*a && p < (int)sizeof(pr) - 1) pr[p++] = *a++;
            for (int j = 0; w->editbuf[j] && p < (int)sizeof(pr) - 2; j++) pr[p++] = w->editbuf[j];
            pr[p++] = '_';
            pr[p] = 0;
            draw_text(bx, by, pr, THEME_CYAN);
        } else if (w->fconfirm && w->fsel >= 0 && w->fsel < n) {
            char pr[64]; int p = 0; const char *a = "Delete ";
            while (*a) pr[p++] = *a++;
            for (int j = 0; e[w->fsel].name[j] && p < 28; j++) pr[p++] = e[w->fsel].name[j];
            const char *b = "?  d/y=confirm  any key=cancel";
            for (int j = 0; b[j] && p < (int)sizeof(pr) - 1; j++) pr[p++] = b[j];
            pr[p] = 0;
            draw_text(bx, by, pr, THEME_RED);
        } else {
            const char *sm = g_fsort == 1 ? "size" : g_fsort == 2 ? "date" : "name";
            char hdr[160]; int hp = 0;
            const char *cwd = FCWD(w);
            for (int j = 0; cwd[j] && hp < 40; j++) hdr[hp++] = cwd[j];
            const char *base = "   Enter:open bksp:up  d:del r:ren n:new  c/x/v:copy/cut/paste  w:wall o:sort=";
            for (int j = 0; base[j] && hp < (int)sizeof(hdr) - 8; j++) hdr[hp++] = base[j];
            for (int j = 0; sm[j] && hp < (int)sizeof(hdr) - 1; j++) hdr[hp++] = sm[j];
            hdr[hp] = 0;
            draw_text(bx, by, hdr, THEME_TEXT);
        }
        fb_fill_rect(bx - 2, by + 17, w->w - 14, 1, THEME_BORDER_DIM);
        draw_text(bx, by + 20, "NAME", THEME_TEXT_DIM);
        draw_text(bx + 22 * font_width, by + 20, "SIZE / DATE", THEME_TEXT_DIM);
        fb_fill_rect(bx - 2, by + 36, w->w - 14, 1, THEME_BORDER_DIM);
        int rows = (w->h - TITLEBAR_H - 66) / 18;
        if (rows < 1) rows = 1;
        int top = 0;
        if (w->fsel >= rows) top = w->fsel - rows + 1;
        for (int i = top; i < n && i < top + rows; i++) {
            int ry = by + 40 + (i - top)*18;
            if (i == w->fsel)
                fb_fill_rect(bx - 2, ry - 2, w->w - 14, 18, THEME_SELECT);
            else if ((i - top) & 1)
                fb_fill_rect(bx - 2, ry - 2, w->w - 14, 18, THEME_PANEL_TITLE);
            int nl = 0; while (e[i].name[nl]) nl++;
            int isdir = (nl > 0 && e[i].name[nl-1] == '/');
            draw_file_icon(bx - 1, ry, isdir, e[i].name);
            char line[48]; int p = 0; line[p++]=' '; line[p++]=' ';
            for (int j = 0; e[i].name[j] && p < 28; j++) line[p++] = e[i].name[j];
            int name_end = p;
            while (p < 22) line[p++] = ' ';
            if (isdir) {
                const char *d = "(dir)"; for (int z = 0; d[z]; z++) line[p++] = d[z];
            } else {
                line[p++]='('; uint32_t s=e[i].size; char num[12]; int k=0;
                if (!s) num[k++]='0';
                while (s) { num[k++]='0'+s%10; s/=10; }
                while (k) line[p++]=num[--k];
                line[p++]='b'; line[p++]=')';
                if (e[i].date && p < 36) {
                    int yr=(e[i].date>>9)+1980, mo=(e[i].date>>5)&15, dy=e[i].date&31;
                    line[p++]=' ';
                    line[p++]='0'+(yr/1000)%10; line[p++]='0'+(yr/100)%10; line[p++]='0'+(yr/10)%10; line[p++]='0'+yr%10;
                    line[p++]='-'; line[p++]='0'+(mo/10)%10; line[p++]='0'+mo%10;
                    line[p++]='-'; line[p++]='0'+(dy/10)%10; line[p++]='0'+dy%10;
                }
            }
            line[p]=0;
            uint32_t namecol = isdir ? THEME_AMBER : file_color(e[i].name);
            char nsave = line[name_end]; line[name_end] = 0;
            draw_text(bx, ry, line, namecol);
            line[name_end] = nsave;
            draw_text(bx + name_end * font_width, ry, line + name_end, THEME_TEXT_DIM);
        }
        {
            unsigned long tot = 0; for (int i = 0; i < n; i++) tot += e[i].size;
            char ft[48]; int p = 0; char num[16]; int k;
            int v = n; k = 0; if (!v) num[k++] = '0'; while (v) { num[k++] = '0' + v % 10; v /= 10; } while (k) ft[p++] = num[--k];
            const char *a = " items, "; for (int z = 0; a[z]; z++) ft[p++] = a[z];
            unsigned long kb = tot / 1024; k = 0; if (!kb) num[k++] = '0'; while (kb) { num[k++] = '0' + (int)(kb % 10); kb /= 10; } while (k) ft[p++] = num[--k];
            const char *b2 = " KB"; for (int z = 0; b2[z]; z++) ft[p++] = b2[z]; ft[p] = 0;
            draw_text(bx, w->y + w->h - 18, ft, THEME_TEXT_DIM);
        }
        break;
    }
    case KIND_APP: {
        uint32_t *cb; int gw, gh;
        if (w->app && app_gfx_get((app_t *)w->app, &cb, &gw, &gh)) {
            int s = gfx_scale(gw, gh);
            fb_blit_scaled(bx - 2, by - 2, cb, gw, gh, s);
        } else if (w->app) {
            app_set_grid((app_t *)w->app, (w->w - 14) / font_width, (w->h - TITLEBAR_H - 14) / font_height);
            app_render((app_t *)w->app, bx - 2, by - 2, focused);
        }
        break;
    }
    case KIND_WAYLAND: {
        struct wl_layer ly[24];
        int wci = (int)(long)w->app - 1;
        int nly = (wci >= 0) ? wl_client_layers(wci, ly, 24) : wl_layers(ly, 24);
        if (nly > 0) {
            int maxw = w->w - 8, maxh = w->h - TITLEBAR_H - 8;
            for (int i = 0; i < nly; i++) {
                if (!ly[i].px) continue;
                for (uint32_t yy = 0; yy < ly[i].h; yy++) {
                    int dy = ly[i].y + (int)yy;
                    if (dy < 0 || dy >= maxh) continue;
                    const uint32_t *row = (const uint32_t *)((const uint8_t *)ly[i].px + (unsigned long)yy * ly[i].stride);
                    for (uint32_t xx = 0; xx < ly[i].w; xx++) {
                        int dx = ly[i].x + (int)xx;
                        if (dx < 0 || dx >= maxw) continue;
                        uint32_t src = row[xx];
                        uint32_t a = (ly[i].format == 0) ? (src >> 24) : 255u;
                        if (!a) continue;
                        uint32_t out;
                        if (a == 255u) out = src & 0x00FFFFFFu;
                        else {
                            uint32_t d = fb_get_pixel(bx - 2 + dx, by - 2 + dy);
                            uint32_t inv = 255u - a;
                            uint32_t r = ((src >> 16) & 0xff) + (((d >> 16) & 0xff) * inv) / 255u;
                            uint32_t g = ((src >>  8) & 0xff) + (((d >>  8) & 0xff) * inv) / 255u;
                            uint32_t b = ( src        & 0xff) + (( d        & 0xff) * inv) / 255u;
                            if (r > 255u) r = 255u; if (g > 255u) g = 255u; if (b > 255u) b = 255u;
                            out = (r << 16) | (g << 8) | b;
                        }
                        fb_pixel(bx - 2 + dx, by - 2 + dy, out);
                    }
                }
            }
        } else {
            fb_text(bx + 4, by + 4, "waiting for a client to commit a surface...", THEME_TEXT_DIM, 1);
        }
        break;
    }
    case KIND_CLOCK: {
        uint64_t sec = timer_ticks() / timer_hz();
        char t[6]; u2(sec/60, t); t[2]=':'; u2(sec%60, t+3);
        fb_text(w->x + 28, by + 18, t, THEME_GREEN, 5);
        break;
    }
    case KIND_SYSMON: {
        uint64_t tot = pmm_total_bytes(), fre = pmm_free_bytes();
        uint64_t used = tot > fre ? tot - fre : 0;
        int barw = w->w - 32, pct = tot ? (int)(used * 100 / tot) : 0;
        char line[64];

        draw_text(bx, by, "Memory", THEME_CYAN);
        int yb = by + 18;
        fb_fill_rect(bx, yb, barw, 14, THEME_PANEL_TITLE);
        uint32_t bc = pct < 70 ? THEME_GREEN : (pct < 90 ? THEME_AMBER : THEME_RED);
        fb_fill_rect(bx, yb, barw * pct / 100, 14, bc);
        box(bx, yb, barw, 14, THEME_BORDER_DIM);
        int p = 0;
        p += unum(used/(1024*1024), line+p); line[p++]=' '; line[p++]='/'; line[p++]=' ';
        p += unum(tot/(1024*1024), line+p);
        const char *u = " MiB used"; for (int i=0;u[i];i++) line[p++]=u[i]; line[p]=0;
        draw_text(bx, yb + 20, line, THEME_TEXT);

        draw_text(bx, yb + 46, "Tasks", THEME_CYAN);
        int nt = task_count();
        for (int i = 0; i < nt && i < 20; i++)
            fb_fill_rect(bx + 60 + i*10, yb + 46, 7, 11, THEME_MAGENTA);
        p = 0; p += unum((uint64_t)nt, line+p); line[p]=0;
        draw_text(bx + 60 + (nt<20?nt:20)*10 + 6, yb + 46, line, THEME_TEXT);

        char up[40]; p = 0;
        const char *uh = "Uptime "; for (int i=0;uh[i];i++) up[p++]=uh[i];
        p += unum(timer_ticks()/timer_hz(), up+p); up[p++]='s'; up[p]=0;
        draw_text(bx, yb + 72, up, THEME_TEXT);

        draw_text(bx, yb + 98, "Network", THEME_CYAN);
        net_settings_t ns = net_settings();
        const uint8_t *ip = ns.ip, *gw = ns.gateway;
        char net[64]; p = 0;
        const char *ih = "IP "; for (int i=0;ih[i];i++) net[p++]=ih[i];
        for (int k=0;k<4;k++){ p+=unum(ip[k],net+p); if(k<3)net[p++]='.'; }
        const char *gh = "  gw "; for (int i=0;gh[i];i++) net[p++]=gh[i];
        for (int k=0;k<4;k++){ p+=unum(gw[k],net+p); if(k<3)net[p++]='.'; }
        net[p]=0;
        draw_text(bx, yb + 116, net, THEME_TEXT);

        static uint64_t df_free, df_total, df_at = (uint64_t)-1;
        uint64_t nowt = timer_ticks();
        if (df_at == (uint64_t)-1 || nowt - df_at > 500) { vfs_df(&df_free, &df_total); df_at = nowt; }
        draw_text(bx, yb + 142, "Disk", THEME_CYAN);
        if (df_total) {
            uint64_t dused = df_total > df_free ? df_total - df_free : 0;
            int dpct = (int)(dused * 100 / df_total), yd = yb + 160;
            fb_fill_rect(bx, yd, barw, 14, THEME_PANEL_TITLE);
            uint32_t dc = dpct < 70 ? THEME_GREEN : (dpct < 90 ? THEME_AMBER : THEME_RED);
            fb_fill_rect(bx, yd, barw * dpct / 100, 14, dc);
            box(bx, yd, barw, 14, THEME_BORDER_DIM);
            p = 0;
            p += unum(dused/(1024*1024), line+p); line[p++]=' '; line[p++]='/'; line[p++]=' ';
            p += unum(df_total/(1024*1024), line+p);
            const char *du = " MiB used"; for (int i=0;du[i];i++) line[p++]=du[i]; line[p]=0;
            draw_text(bx, yd + 20, line, THEME_TEXT);
        } else {
            draw_text(bx, yb + 160, "no disk", THEME_TEXT_DIM);
        }
        break;
    }
    case KIND_ABOUT: {
        const char *L[] = { "OS-DEV", "", "x86_64, built from scratch", "",
            "kernel . memory . tasks",
            "FAT32 . TCP . TLS 1.3",
            "JS engine . web browser",
            "scriptable shell . editor",
            "calc . image viewer . games" };
        for (unsigned i = 0; i < sizeof(L)/sizeof(L[0]); i++)
            draw_text(bx, by + i*16, L[i], (i == 0 || i >= 4) ? THEME_CYAN : THEME_TEXT);
        fb_fill_rect(bx, by + 14, w->w - 24, 1, THEME_BORDER_DIM);
        break;
    }
    default:
        draw_text(bx, by, w->title, THEME_TEXT);
        break;
    }
}

static void fcircle(int cx, int cy, int r, uint32_t c) {
    for (int dy = -r; dy <= r; dy++)
        for (int dx = -r; dx <= r; dx++)
            if (dx*dx + dy*dy <= r*r) fb_pixel(cx + dx, cy + dy, c);
}
#define ICON_SZ 14
static void draw_icon(int kind, int x, int y) {
    int cx = x + 7, cy = y + 7;
    switch (kind) {
    case KIND_FILES:
        fb_fill_rect(x + 1, y + 3, 6, 2, 0xB8860A);
        fb_fill_rect(x + 1, y + 4, 12, 8, THEME_AMBER);
        fb_fill_rect(x + 1, y + 4, 12, 1, THEME_TEXT);
        break;
    case KIND_CLOCK:
        fcircle(cx, cy, 6, THEME_TEXT);
        fb_fill_rect(cx, cy - 4, 1, 5, THEME_VOID);
        fb_fill_rect(cx, cy, 4, 1, THEME_VOID);
        break;
    case KIND_SYSMON:
        fb_fill_rect(x + 2,  y + 8, 2, 4, THEME_GREEN);
        fb_fill_rect(x + 6,  y + 5, 2, 7, THEME_AMBER);
        fb_fill_rect(x + 10, y + 3, 2, 9, THEME_CYAN);
        break;
    case KIND_WELCOME:
    case KIND_ABOUT:
        fcircle(cx, cy, 6, THEME_TEXT);
        fb_fill_rect(cx, y + 3, 1, 2, THEME_MAGENTA);
        fb_fill_rect(cx, y + 6, 1, 5, THEME_MAGENTA);
        break;
    default:
        for (int dy = -6; dy <= 6; dy++) {
            int half = 6 - (dy < 0 ? -dy : dy);
            if (half > 0) fb_fill_rect(cx - half, cy + dy, half * 2, 1, THEME_TEXT_DIM);
        }
        fb_fill_rect(cx - 1, cy - 1, 2, 2, THEME_MAGENTA);
        break;
    }
}
static void draw_file_icon(int x, int y, int isdir, const char *name) {
    if (isdir) {
        fb_fill_rect(x + 1, y + 3, 6, 2, 0xB8860A);
        fb_fill_rect(x + 1, y + 4, 12, 8, THEME_AMBER);
        fb_fill_rect(x + 1, y + 4, 12, 1, THEME_TEXT);
        return;
    }
    uint32_t c = file_color(name);
    switch (file_kind(name)) {
    case FK_IMAGE: {
        static const int mw[4] = {1,3,5,7};
        box(x + 1, y + 2, 12, 10, c);
        for (int i = 0; i < 4; i++) fb_fill_rect(x + 7 - mw[i] / 2, y + 8 + i, mw[i], 1, c);
        fcircle(x + 10, y + 5, 1, c);
        break;
    }
    case FK_CODE: {
        static const int lx[5] = {4,3,2,3,4}, rx[5] = {8,9,10,9,8};
        for (int i = 0; i < 5; i++) {
            fb_fill_rect(x + lx[i], y + 4 + i, 2, 1, c);
            fb_fill_rect(x + rx[i], y + 4 + i, 2, 1, c);
        }
        break;
    }
    case FK_ARCHIVE:
        box(x + 2, y + 2, 10, 10, c);
        fb_fill_rect(x + 2, y + 6, 10, 1, c);
        fb_fill_rect(x + 6, y + 2, 1, 4, c);
        break;
    case FK_AUDIO:
        fcircle(x + 4, y + 10, 2, c);
        fb_fill_rect(x + 5, y + 3, 1, 7, c);
        fb_fill_rect(x + 6, y + 3, 2, 3, c);
        break;
    case FK_EXEC: {
        static const int w0[8] = {1,2,3,4,4,3,2,1};
        for (int i = 0; i < 8; i++) fb_fill_rect(x + 4, y + 3 + i, w0[i], 1, c);
        break;
    }
    case FK_ROM:
        fb_fill_rect(x + 2, y + 4, 10, 8, c);
        fb_fill_rect(x + 5, y + 2, 4, 2, c);
        break;
    default: {
        uint32_t dim = (c >> 1) & 0x7F7F7F;
        fb_fill_rect(x + 3, y + 1, 8, 12, c);
        fb_fill_rect(x + 4, y + 4, 6, 1, dim);
        fb_fill_rect(x + 4, y + 7, 6, 1, dim);
        fb_fill_rect(x + 4, y + 10, 4, 1, dim);
        break;
    }
    }
}

static void draw_window(const window_t *w, int focused) {
    int x = w->x, y = w->y, ww = w->w, hh = w->h;

    fb_fill_rect(x, y, ww, hh, w->body);
    fb_set_clip(x, y, x + ww, y + hh);
    draw_content(w, focused);
    fb_reset_clip();

    fb_fill_rect(x, y, ww, TITLEBAR_H, focused ? THEME_PANEL_TITLE : THEME_PANEL);
    fb_fill_rect(x, y + TITLEBAR_H - 1, ww, 1, focused ? THEME_MAGENTA : THEME_BORDER_DIM);
    const char *titletext = w->title;
    draw_icon(w->kind, x + 8, y + (TITLEBAR_H - ICON_SZ) / 2);
    draw_text(x + 28, y + (TITLEBAR_H - font_height) / 2 + 1, titletext, focused ? THEME_TEXT : THEME_TEXT_DIM);

    int cbx = x + ww - 21, cby = y + 6;
    fb_fill_rect(cbx, cby, 14, 14, THEME_VOID);
    stroke_rect(cbx, cby, 14, 14, 1, focused ? THEME_RED : THEME_BORDER_DIM);
    draw_text(cbx + 3, cby - 1, "x", focused ? THEME_TEXT : THEME_TEXT_DIM);

    for (int i = 4; i < GRIP; i += 4)
        fb_fill_rect(x + ww - i, y + hh - 3, i - 2, 2, THEME_BORDER_DIM);

    glow_border(x, y, ww, hh, focused ? THEME_MAGENTA : THEME_BORDER_DIM, THEME_VOID);
    fb_fill_rect(x + 1, y + TITLEBAR_H, ww - 2, 1, focused ? THEME_MAGENTA : THEME_BORDER_DIM);
    if (focused) hud_corners(x - 2, y - 2, ww + 4, hh + 4, 8, THEME_CYAN);
}

static uint32_t *decode_wallpaper(const char *name) {
    long npix = (long)screen_w * screen_h;
    uint8_t *file = kmalloc(512 * 1024);
    if (!file) return NULL;
    long n = vfs_read(name, file, 512 * 1024);
    if (n <= 0) { kfree(file); return NULL; }
    int w = 0, h = 0;
    uint8_t *rgba = decode_image(file, (int)n, &w, &h);
    kfree(file);
    if (!rgba || w <= 0 || h <= 0) { if (rgba) kfree(rgba); return NULL; }
    uint32_t *bmp = kmalloc((size_t)npix * 4);
    if (!bmp) { kfree(rgba); return NULL; }
    for (int dy = 0; dy < screen_h; dy++) {
        int sy = (int)((long)dy * h / screen_h);
        for (int dx = 0; dx < screen_w; dx++) {
            int sx = (int)((long)dx * w / screen_w);
            const uint8_t *p = &rgba[((long)sy * w + sx) * 4];
            bmp[(long)dy * screen_w + dx] = ((uint32_t)p[0] << 16) | ((uint32_t)p[1] << 8) | p[2];
        }
    }
    kfree(rgba);
    return bmp;
}

int desktop_load_image(const char *name, unsigned *buf, int cw, int ch, int *outwh) {
    if (cw <= 0 || ch <= 0) return -1;
    uint8_t *file = kmalloc(512 * 1024);
    if (!file) return -1;
    long n = vfs_read(name, file, 512 * 1024);
    if (n <= 0) { kfree(file); return -1; }
    int w = 0, h = 0;
    uint8_t *rgba = decode_image(file, (int)n, &w, &h);
    kfree(file);
    if (!rgba || w <= 0 || h <= 0) { if (rgba) kfree(rgba); return -1; }

    int dw = cw, dh = (int)((long)cw * h / w);
    if (dh > ch) { dh = ch; dw = (int)((long)ch * w / h); }
    if (dw < 1) dw = 1;
    if (dh < 1) dh = 1;
    int ox = (cw - dw) / 2, oy = (ch - dh) / 2;
    for (int y = 0; y < ch; y++)
        for (int x = 0; x < cw; x++) {
            int rx = x - ox, ry = y - oy;
            unsigned px = THEME_VOID;
            if (rx >= 0 && rx < dw && ry >= 0 && ry < dh) {
                int sx = (int)((long)rx * w / dw), sy = (int)((long)ry * h / dh);
                const uint8_t *p = &rgba[((long)sy * w + sx) * 4];
                px = ((unsigned)p[0] << 16) | ((unsigned)p[1] << 8) | p[2];
            }
            buf[(long)y * cw + x] = px;
        }
    kfree(rgba);
    outwh[0] = w; outwh[1] = h;
    return 0;
}

static inline int wp_cl(int v) { return v < 0 ? 0 : (v > 255 ? 255 : v); }
static void wp_px(uint32_t *buf, int w, int h, int x, int y, uint32_t c) {
    if ((unsigned)x < (unsigned)w && (unsigned)y < (unsigned)h) buf[(size_t)y * w + x] = c;
}
static void wp_line(uint32_t *buf, int w, int h, int x0, int y0, int x1, int y1, uint32_t c) {
    int dx = x1 - x0, dy = y1 - y0;
    int adx = dx < 0 ? -dx : dx, ady = dy < 0 ? -dy : dy;
    int sx = dx < 0 ? -1 : 1, sy = dy < 0 ? -1 : 1;
    int err = (adx > ady ? adx : -ady) / 2, e2;
    for (;;) {
        wp_px(buf, w, h, x0, y0, c);
        if (x0 == x1 && y0 == y1) break;
        e2 = err;
        if (e2 > -adx) { err -= ady; x0 += sx; }
        if (e2 <  ady) { err += adx; y0 += sy; }
    }
}

static void make_wallpaper(uint32_t *buf, int w, int h) {
    const uint32_t SKY_TOP = THEME_VOID, SKY_HOR = 0x2A0A3E;
    const uint32_t GROUND = 0x03010A;
    int horizon = h * 58 / 100;
    int gx = w / 2;

    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++) {
            uint32_t base = (y < horizon) ? lerp(SKY_TOP, SKY_HOR, y, horizon - 1) : GROUND;
            int r = (base >> 16) & 0xFF, g = (base >> 8) & 0xFF, b = base & 0xFF;
            if (y < horizon) {
                unsigned hs = (unsigned)x * 374761393u + (unsigned)y * 668265263u;
                hs ^= hs >> 13; hs *= 1274126177u;
                if ((hs % 1700u) < 3u) { int br = (90 + (int)(hs % 130u)) * (horizon - y) / horizon; r += br; g += br; b += br; }
            }
            buf[(size_t)y * w + x] = (uint32_t)(wp_cl(r) << 16 | wp_cl(g) << 8 | wp_cl(b));
        }

    #define WP_DIM(c, pct) ((uint32_t)((((((c) >> 16) & 0xFF) * (pct) / 100) << 16) | \
                                       (((((c) >>  8) & 0xFF) * (pct) / 100) <<  8) | \
                                        ((((c)        & 0xFF) * (pct) / 100))))

    int sr = h * 18 / 100, gy = horizon;
    long sr2 = (long)sr * sr;
    for (int y = 0; y < horizon; y++)
        for (int x = 0; x < w; x++) {
            long dx = x - gx, dy = y - gy, d2 = dx * dx + dy * dy;
            if (d2 >= sr2) continue;
            int ring = (int)(d2 * 6 / sr2);
            if (ring & 1) continue;
            uint32_t rc = (ring == 0) ? THEME_MAGENTA : (ring == 2) ? THEME_CYAN : THEME_VIOLET;
            buf[(size_t)y * w + x] = WP_DIM(rc, 34);
        }

    wp_line(buf, w, h, 0, horizon, w - 1, horizon, WP_DIM(THEME_MAGENTA, 44));
    if (horizon + 1 < h) wp_line(buf, w, h, 0, horizon + 1, w - 1, horizon + 1, WP_DIM(THEME_MAGENTA, 28));

    for (int i = 0; i <= 20; i++) {
        int bx = (int)((long)i * (w - 1) / 20);
        wp_line(buf, w, h, bx, h - 1, gx, horizon, WP_DIM((i & 1) ? THEME_VIOLET : THEME_CYAN, 20));
    }
    for (int i = 1; i <= 12; i++) {
        long t = (long)i * 1024 / 12;
        int gy2 = horizon + (int)((long)(h - horizon) * (t * t) / (1024L * 1024L));
        wp_line(buf, w, h, 0, gy2, w - 1, gy2, WP_DIM(lerp(THEME_CYAN, THEME_VIOLET, i, 12), 24));
    }

    for (int y = 0; y < h; y += 3)
        for (int x = 0; x < w; x++) {
            uint32_t c = buf[(size_t)y * w + x];
            int r = (int)((c >> 16) & 0xFF) * 80 / 100, g = (int)((c >> 8) & 0xFF) * 80 / 100, b = (int)(c & 0xFF) * 80 / 100;
            buf[(size_t)y * w + x] = (uint32_t)(r << 16 | g << 8 | b);
        }
}

static void load_wallpaper(void) {
    wallpaper_bmp = kmalloc((size_t)screen_w * screen_h * 4);
    if (wallpaper_bmp) make_wallpaper(wallpaper_bmp, screen_w, screen_h);
}

int desktop_set_wallpaper(const char *name) {
    uint32_t *next = decode_wallpaper(name);
    if (!next) return -1;
    uint64_t f = wp_irq_save();
    uint32_t *old = wallpaper_bmp;
    wallpaper_bmp = next;
    wp_irq_restore(f);
    kfree(old);
    wallpaper_repaint = 1;
    return 0;
}

static int ctx_nrows(void) { return ctx_kind == 1 ? CTX_DESK_ROWS : CTX_ROWS; }
static int ctx_w(void)     { return ctx_kind == 1 ? CTX_DESK_W    : CTX_W;     }

static int ctx_row_at(int px, int py) {
    if (px < ctx_x || px >= ctx_x + ctx_w()) return -1;
    int r = (py - (ctx_y + 2)) / CTX_ROW_H;
    return (r >= 0 && r < ctx_nrows()) ? r : -1;
}

static void draw_clock_pill(void) {
    struct rtc_time tm; rtc_now(&tm);
    char clk[24]; int q = 0;
    clk[q++]='0'+(tm.year/1000)%10; clk[q++]='0'+(tm.year/100)%10;
    clk[q++]='0'+(tm.year/10)%10;   clk[q++]='0'+tm.year%10;
    clk[q++]='-'; u2((uint64_t)tm.month, clk+q); q+=2;
    clk[q++]='-'; u2((uint64_t)tm.day,   clk+q); q+=2;
    clk[q++]=' '; clk[q++]=' ';
    u2((uint64_t)tm.hour, clk+q); q+=2; clk[q++]=':';
    u2((uint64_t)tm.min,  clk+q); q+=2; clk[q++]=':';
    u2((uint64_t)tm.sec,  clk+q); q+=2; clk[q]=0;
    int clkw = clk_pill_w(), clkx = screen_w - clkw - 8;
    fb_fill_rect(clkx, start_y, clkw, start_h, THEME_PANEL_TITLE);
    glow_border(clkx, start_y, clkw, start_h, THEME_CYAN, THEME_VOID);
    draw_text(clkx + 14, start_y + 4, clk, THEME_TEXT);
}

enum { SNAP_NONE = 0, SNAP_LEFT, SNAP_RIGHT, SNAP_MAX };

#define SNAP_EDGE 12

static int snap_zone_at(int mx, int my) {
    if (my <= SNAP_EDGE)              return SNAP_MAX;
    if (mx <= SNAP_EDGE)              return SNAP_LEFT;
    if (mx >= screen_w - 1 - SNAP_EDGE) return SNAP_RIGHT;
    return SNAP_NONE;
}

static void snap_zone_rect(int zone, int *x, int *y, int *w, int *h) {
    int half = screen_w / 2;
    *y = 0; *h = screen_h - TASKBAR_H;
    switch (zone) {
        case SNAP_LEFT:  *x = 0;    *w = half;     break;
        case SNAP_RIGHT: *x = half; *w = half;     break;
        default:         *x = 0;    *w = screen_w; break;
    }
}

static int snap_hint = SNAP_NONE;

static void tint_rect(int x, int y, int w, int h, uint32_t c, int num, int den) {
    if (!scenebuf) return;
    if (x < 0) { w += x; x = 0; }
    if (y < 0) { h += y; y = 0; }
    if (x + w > screen_w) w = screen_w - x;
    if (y + h > screen_h) h = screen_h - y;
    if (w <= 0 || h <= 0) return;
    for (int dy = 0; dy < h; dy++) {
        uint32_t *row = scenebuf + (size_t)(y + dy) * screen_w + x;
        for (int dx = 0; dx < w; dx++)
            row[dx] = lerp(row[dx], c, num, den);
    }
}

static void render_scene(void) {
    fb_set_target(scenebuf);
    wp_h = screen_h;
    {
        uint64_t f = wp_irq_save();
        if (wallpaper_bmp)
            memcpy(scenebuf, wallpaper_bmp, (size_t)screen_w * screen_h * 4);
        else
            vgrad(0, 0, screen_w, screen_h, WP_TOP, WP_BOT);
        wp_irq_restore(f);
    }

    for (int i = 0; i < win_count; i++)
        if (!windows[i].minimized)
            draw_window(&windows[i], i == win_count - 1);

    if (snap_hint != SNAP_NONE) {
        int px, py, pw, ph;
        snap_zone_rect(snap_hint, &px, &py, &pw, &ph);
        tint_rect(px, py, pw, ph, THEME_MAGENTA, 22, 100);
        stroke_rect(px, py, pw, ph, 2, THEME_MAGENTA);
        hud_corners(px, py, pw, ph, 22, THEME_CYAN);
    }

    int ty = screen_h - TASKBAR_H;
    fb_fill_rect(0, ty, screen_w, TASKBAR_H, THEME_PANEL_TITLE);
    fb_fill_rect(0, ty, screen_w, 2, THEME_CYAN);

    fb_fill_rect(start_x, start_y, start_w, start_h, menu_open ? THEME_PANEL : THEME_PANEL_TITLE);
    glow_border(start_x, start_y, start_w, start_h, menu_open ? THEME_MAGENTA : THEME_CYAN, THEME_VOID);
    int gi_x = start_x + 9, gi_y = start_y + (start_h - 10) / 2;
    fb_fill_rect(gi_x,     gi_y,     4, 4, THEME_TEXT);
    fb_fill_rect(gi_x + 6, gi_y,     4, 4, THEME_TEXT);
    fb_fill_rect(gi_x,     gi_y + 6, 4, 4, THEME_TEXT);
    fb_fill_rect(gi_x + 6, gi_y + 6, 4, 4, THEME_TEXT);
    draw_text(start_x + 26, start_y + 4, "Apps", THEME_TEXT);

    int clkw = clk_pill_w(), clkx = screen_w - clkw - 8;

    for (int i = 0; i < win_count; i++) {
        int cx = TB_CHIPX0 + i * (TB_CHIPW + TB_CHIPGAP);
        if (cx + TB_CHIPW > chips_right_bound()) break;
        int foc = (i == win_count - 1);
        int mini = windows[i].minimized;
        fb_fill_rect(cx, start_y, TB_CHIPW, start_h, foc ? THEME_PANEL_TITLE : THEME_PANEL);
        glow_border(cx, start_y, TB_CHIPW, start_h, foc ? THEME_MAGENTA : THEME_BORDER_DIM, THEME_VOID);
        draw_icon(windows[i].kind, cx + 6, start_y + (start_h - ICON_SZ) / 2);
        char t[18]; int n = 0; const char *s = windows[i].title;
        while (s && s[n] && n < 12) { t[n] = s[n]; n++; } t[n] = 0;
        draw_text(cx + 26, start_y + 4, t, mini ? THEME_TEXT_DIM : THEME_TEXT);
    }
    {
        int wsw = WS_PILL_W, wsx = clkx - wsw - 8;
        if (wsx > TB_CHIPX0) {
            fb_fill_rect(wsx, start_y, wsw, start_h, THEME_PANEL);
            glow_border(wsx, start_y, wsw, start_h, THEME_BORDER_DIM, THEME_VOID);
            for (int k = 0; k < WS_N; k++) {
                int bx = wsx + 4 + k * 16;
                int here = (k == cur_ws), used = here ? win_count : ws_count[k];
                if (here) fb_fill_rect(bx, start_y + 3, 14, start_h - 6, THEME_SELECT);
                char d[2] = { (char)('1' + k), 0 };
                draw_text(bx + 4, start_y + 4, d,
                          here ? THEME_MAGENTA : (used ? THEME_TEXT_DIM : THEME_BORDER_DIM));
            }
        }
    }
    draw_clock_pill();

    if (menu_open) {
        int mh = MENU_PERCOL * MENU_ITEM_H + 4, mw = MENU_COLS * MENU_W, my0 = ty - mh;
        fb_fill_rect(start_x, my0, mw, mh, THEME_PANEL);
        fb_fill_rect(start_x, my0, mw, 2, THEME_CYAN);
        for (int c = 1; c < MENU_COLS; c++)
            fb_fill_rect(start_x + c * MENU_W, my0 + 4, 1, mh - 8, THEME_BORDER_DIM);
        glow_border(start_x, my0, mw, mh, THEME_CYAN, THEME_VOID);
        hud_corners(start_x - 2, my0 - 2, mw + 4, mh + 4, 10, THEME_CYAN);
        for (int i = 0; i < MENU_N; i++) {
            int col = i / MENU_PERCOL, row = i % MENU_PERCOL;
            int ix = start_x + col * MENU_W, iy = my0 + 4 + row * MENU_ITEM_H;
            if (i == menu_sel) {
                fb_fill_rect(ix + 2, iy, MENU_W - 4, MENU_ITEM_H, THEME_SELECT);
                fb_fill_rect(ix + 2, iy, 2, MENU_ITEM_H, THEME_MAGENTA);
            }
            draw_icon(menu[i].kind, ix + 8, iy + (MENU_ITEM_H - ICON_SZ) / 2);
            draw_text(ix + 28, iy + 2, menu[i].label, i == menu_sel ? THEME_TEXT : THEME_TEXT_DIM);
        }
    }

    if (ctx_open && (ctx_kind == 1 || (ctx_win >= 0 && ctx_win < win_count))) {
        static const char *desk_rows[CTX_DESK_ROWS] = {
            "Show Desktop", "Show All Windows", "Change Wallpaper",
        };
        const char *win_rows[CTX_ROWS] = {
            windows[ctx_kind == 0 ? ctx_win : 0].maximized ? "Restore" : "Maximize",
            "Minimize", "Snap Left", "Snap Right", "Close",
        };
        const char **rows = (ctx_kind == 1) ? desk_rows : win_rows;
        int nr = ctx_nrows(), cw = ctx_w(), ch = nr * CTX_ROW_H + 4;
        fb_fill_rect(ctx_x, ctx_y, cw, ch, THEME_PANEL);
        fb_fill_rect(ctx_x, ctx_y, cw, 2, THEME_CYAN);
        glow_border(ctx_x, ctx_y, cw, ch, THEME_CYAN, THEME_VOID);
        int sel = ctx_row_at(mouse_x(), mouse_y());
        for (int i = 0; i < nr; i++) {
            int iy = ctx_y + 2 + i * CTX_ROW_H;
            if (i == sel) {
                fb_fill_rect(ctx_x + 2, iy, cw - 4, CTX_ROW_H, THEME_SELECT);
                fb_fill_rect(ctx_x + 2, iy, 2, CTX_ROW_H, THEME_MAGENTA);
            }
            draw_text(ctx_x + 12, iy + 3, rows[i], i == sel ? THEME_TEXT : THEME_TEXT_DIM);
        }
    }

    if (help_open) {
        static const char *H[] = {
            "F1    this help",        "F2    switch window",
            "F3 / Super+Down  min",   "F4 / Super+Up  maximize",
            "F5 / Super+Left  snap",  "F6 / Super+Right snap",
            "F7 / Alt+Tab  switcher", "F8 / Alt+F4  close",
            "F9 / Super   Apps menu",
            "F12   screenshot to disk",
            "Ctrl+Alt+Left/Right  workspace",
            "Super+1..4  go to workspace",
            "+Shift  send window there",
            "",
            "MOUSE:",
            "Drag the title bar to move a window",
            "(double-click it, or drag to the top edge, to",
            "maximize; drag to a side edge to tile that half),",
            "drag the bottom-right corner to resize,",
            "click [x] to close, click a taskbar chip to",
            "raise (or restore) that window.",
            "Right-click a title bar for a menu (maximize,",
            "minimize, snap left/right, close).",
            "Right-click the desktop for a menu (show",
            "desktop, show all windows, change wallpaper).",
            "",
            "TIPS:",
            "Wheel scrolls the window under the cursor.",
            "In a terminal: drag (or double-click a word)",
            "to select + copy; middle-click pastes.",
            "In the browser: right-click a link to copy",
            "its URL; middle-click pastes into the bar.",
            "In Files: Enter opens, d deletes (press d/y",
            "again to confirm), r renames, n makes a new",
            "folder, w sets an image as wallpaper.",
            "",
            "Press Esc or F1 to close this help.",
        };
        int n = (int)(sizeof(H) / sizeof(H[0]));
        int pw = 380, ph = n * 18 + 40;
        int px = (screen_w - pw) / 2, py = (screen_h - TASKBAR_H - ph) / 2;
        fb_fill_rect(px, py, pw, ph, THEME_PANEL);
        glow_border(px, py, pw, ph, THEME_CYAN, THEME_VOID);
        hud_corners(px - 2, py - 2, pw + 4, ph + 4, 10, THEME_CYAN);
        dither_rect(px, py, pw, 26, THEME_PANEL_TITLE, 0x33224E);
        fb_fill_rect(px, py, pw, 1, THEME_CYAN);
        draw_text(px + 12, py + (26 - font_height) / 2 + 1, "Keyboard Shortcuts", THEME_TEXT);
        for (int i = 0; i < n; i++) {
            int len = 0; while (H[i][len]) len++;
            uint32_t col = (len > 0 && H[i][len - 1] == ':') ? THEME_CYAN : THEME_TEXT;
            draw_text(px + 16, py + 34 + i * 18, H[i], col);
        }
    }

    if (sw_open) {
        if (sw_sel >= win_count) sw_sel = win_count - 1;
        if (sw_sel < 0) sw_sel = 0;
        int rows = win_count > 0 ? win_count : 1;
        int pw = 320, ph = rows * MENU_ITEM_H + 40;
        int px = (screen_w - pw) / 2, py = (screen_h - TASKBAR_H - ph) / 2;
        fb_fill_rect(px, py, pw, ph, THEME_PANEL);
        glow_border(px, py, pw, ph, THEME_CYAN, THEME_VOID);
        hud_corners(px - 2, py - 2, pw + 4, ph + 4, 10, THEME_CYAN);
        dither_rect(px, py, pw, 26, THEME_PANEL_TITLE, 0x33224E);
        fb_fill_rect(px, py, pw, 1, THEME_CYAN);
        draw_text(px + 12, py + (26 - font_height) / 2 + 1, "Windows", THEME_TEXT);
        if (win_count == 0) {
            draw_text(px + 16, py + 34, "(no windows)", THEME_TEXT_DIM);
        } else for (int i = 0; i < win_count; i++) {
            int iy = py + 30 + i * MENU_ITEM_H;
            if (i == sw_sel) {
                fb_fill_rect(px + 4, iy, pw - 8, MENU_ITEM_H, THEME_SELECT);
                fb_fill_rect(px + 4, iy, 2, MENU_ITEM_H, THEME_MAGENTA);
            }
            draw_icon(windows[i].kind, px + 10, iy + (MENU_ITEM_H - ICON_SZ) / 2);
            char t[40]; int n = 0; const char *s = windows[i].title;
            while (s && s[n] && n < 28) { t[n] = s[n]; n++; }
            if (windows[i].minimized) {
                const char *m = " (min)";
                for (int j = 0; m[j] && n < (int)sizeof(t) - 1; j++) t[n++] = m[j];
            }
            t[n] = 0;
            draw_text(px + 32, iy + 4, t, i == sw_sel ? THEME_TEXT : THEME_TEXT_DIM);
        }
    }
}

static int cur_px = -1, cur_py = -1;

static void restore_scene_rect(int x, int y, int w, int h) {
    if (x < 0) { w += x; x = 0; }
    if (y < 0) { h += y; y = 0; }
    if (x + w > screen_w) w = screen_w - x;
    if (y + h > screen_h) h = screen_h - y;
    if (w <= 0 || h <= 0) return;
    for (int j = 0; j < h; j++)
        memcpy(backbuffer + (size_t)(y + j) * screen_w + x,
               scenebuf   + (size_t)(y + j) * screen_w + x, (size_t)w * 4);
}

static uint64_t g_fr_render, g_fr_present; static unsigned g_fr_n;
static unsigned long g_fr_t0;
static uint64_t g_pf_draw, g_pf_pres; static unsigned g_pf_n; static unsigned long g_pf_t0;
static inline uint64_t rdtsc_now(void) {
    unsigned lo, hi; __asm__ volatile("rdtsc" : "=a"(lo), "=d"(hi));
    return ((uint64_t)hi << 32) | lo;
}
static void present_frame(void) {
    int nx = mouse_x(), ny = mouse_y();
    memcpy(backbuffer, scenebuf, (size_t)screen_w * screen_h * 4);
    fb_set_target(backbuffer);
    mouse_paint_at(nx, ny);
    fb_present();
    cur_px = nx; cur_py = ny;
}

static void present_cursor(void) {
    if (cur_px < 0) { present_frame(); return; }
    int cw = mouse_cursor_w(), ch = mouse_cursor_h();
    int nx = mouse_x(), ny = mouse_y();
    fb_set_target(backbuffer);
    restore_scene_rect(cur_px, cur_py, cw, ch);
    mouse_paint_at(nx, ny);
    fb_present_rect(cur_px, cur_py, cw, ch);
    fb_present_rect(nx, ny, cw, ch);
    cur_px = nx; cur_py = ny;
}

static int rects_overlap(int ax, int ay, int aw, int ah, int bx, int by, int bw, int bh);
static void present_window(int idx) {
    if (idx < 0 || idx >= win_count) { return; }
    const window_t *w = &windows[idx];
    if (w->minimized) return;
    int x = w->x, y = w->y, ww = w->w, wh = w->h;
    if (x < 0) x = 0; if (y < 0) y = 0;
    if (x + ww > screen_w) ww = screen_w - x;
    if (y + wh > screen_h) wh = screen_h - y;
    if (ww <= 0 || wh <= 0) return;
    fb_set_target(scenebuf);
    draw_window(w, idx == win_count - 1);
    fb_set_target(backbuffer);
    restore_scene_rect(x, y, ww, wh);
    if (cur_px >= 0 && rects_overlap(x, y, ww, wh, cur_px, cur_py,
                                     mouse_cursor_w(), mouse_cursor_h()))
        mouse_paint_at(cur_px, cur_py);
    fb_present_rect(x, y, ww, wh);
}

static int rects_overlap(int ax, int ay, int aw, int ah, int bx, int by, int bw, int bh) {
    return ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah;
}

static void present_clock(void) {
    int clkw = clk_pill_w(), clkx = screen_w - clkw - 8, ty = screen_h - TASKBAR_H;
    fb_set_target(scenebuf);
    draw_clock_pill();
    fb_set_target(backbuffer);
    restore_scene_rect(clkx, ty, clkw, TASKBAR_H);
    fb_present_rect(clkx, ty, clkw, TASKBAR_H);
}

static int chips_right_bound(void) {
    return screen_w - clk_pill_w() - 8 - WS_PILL_W - 8;
}

static void switch_ws(int to) {
    if (to < 0 || to >= WS_N || to == cur_ws) return;
    for (int i = 0; i < win_count; i++) ws_store[cur_ws][i] = windows[i];
    ws_count[cur_ws] = win_count;
    for (int i = 0; i < ws_count[to]; i++) windows[i] = ws_store[to][i];
    win_count = ws_count[to];
    cur_ws = to;
}

static void move_focused_to_ws(int to) {
    if (to < 0 || to >= WS_N || to == cur_ws || win_count <= 0) return;
    if (ws_count[to] >= MAX_WINDOWS) return;
    int fi = win_count - 1;
    ws_store[to][ws_count[to]++] = windows[fi];
    win_count--;
}

static void raise_window(int idx) {
    window_t tmp = windows[idx];
    for (int i = idx; i < win_count - 1; i++) windows[i] = windows[i + 1];
    windows[win_count - 1] = tmp;
    windows[win_count - 1].minimized = 0;
}
static void sink_window(int idx) {
    window_t tmp = windows[idx];
    for (int i = idx; i > 0; i--) windows[i] = windows[i - 1];
    windows[0] = tmp;
}

static void toggle_maximize(int idx) {
    window_t *w = &windows[idx];
    if (w->maximized) {
        w->x = w->sx; w->y = w->sy; w->w = w->sw; w->h = w->sh;
        w->maximized = 0;
    } else {
        w->sx = w->x; w->sy = w->y; w->sw = w->w; w->sh = w->h;
        snap_zone_rect(SNAP_MAX, &w->x, &w->y, &w->w, &w->h);
        w->maximized = 1;
    }
}
static void snap_window(int idx, int rightside) {
    window_t *w = &windows[idx];
    if (!w->maximized) { w->sx = w->x; w->sy = w->y; w->sw = w->w; w->sh = w->h; }
    snap_zone_rect(rightside ? SNAP_RIGHT : SNAP_LEFT, &w->x, &w->y, &w->w, &w->h);
    w->maximized = 1;
}
static void remove_window(int idx) {
    for (int i = idx; i < win_count - 1; i++) windows[i] = windows[i + 1];
    win_count--;
}

static int ctx_action(int idx, int row) {
    switch (row) {
        case 0: toggle_maximize(idx); return 0;
        case 1: {
            int vis = 0;
            for (int i = 0; i < win_count; i++) if (!windows[i].minimized) vis++;
            if (vis > 1) { windows[idx].minimized = 1; sink_window(idx); return 1; }
            return 0;
        }
        case 2: snap_window(idx, 0); return 0;
        case 3: snap_window(idx, 1); return 0;
        case 4:
            if (windows[idx].kind == KIND_APP && windows[idx].app)
                app_request_kill((app_t *)windows[idx].app);
            else
                remove_window(idx);
            return 1;
    }
    return 0;
}

static int files_is_image(const char *name, int len);

static int ctx_desktop_action(int row) {
    switch (row) {
        case 0:
            for (int i = 0; i < win_count; i++)
                windows[i].minimized = 1;
            return 0;
        case 1:
            for (int i = 0; i < win_count; i++)
                windows[i].minimized = 0;
            return 0;
        case 2: {
            static int wp_idx;
            vfs_dirent *e; int n = files_list_cached("/", &e, 0);
            if (n <= 0) return 0;
            for (int step = 0; step < n; step++) {
                int i = (wp_idx + step) % n;
                const char *name = e[i].name;
                int len = 0; while (name[len]) len++;
                if (len > 0 && files_is_image(name, len) && desktop_set_wallpaper(name) == 0) {
                    wp_idx = (i + 1) % n;
                    return 0;
                }
            }
            return 0;
        }
    }
    return 0;
}

static int wl_window_open;
static void make_app_window(app_t *a) {
    if (win_count >= MAX_WINDOWS) return;
    if (app_out_to_of(a)) {
        kprintf("[desktop] '%s' (pid %d) gets NO window: its output is routed to pid %d's\n",
                app_title(a) ? app_title(a) : "?", app_pid_of(a), app_pid_of(app_out_to_of(a)));
        return;
    }
    kprintf("[desktop] window for '%s' (pid %d)\n",
            app_title(a) ? app_title(a) : "?", app_pid_of(a));
    spawn_n++;
    int aw = app_cols()*font_width + 14, ah = app_rows()*font_height + TITLEBAR_H + 14;
    int m = screen_w / 24, left = m + screen_w * 30 / 100 + m / 2;
    int x = left + (spawn_n % 5) * 22, y = m + (spawn_n % 5) * 22;
    if (x + aw > screen_w - m / 2) x = screen_w - m / 2 - aw;
    if (y + ah > screen_h - TASKBAR_H - m / 2) y = screen_h - TASKBAR_H - m / 2 - ah;
    if (x < m / 2) x = m / 2;
    if (y < m / 2) y = m / 2;
    windows[win_count++] = (window_t){ x, y, aw, ah,
        THEME_PANEL, app_title(a), KIND_APP, a, 0,0,0,0,0,0,0, 0,{0},0, 0, {0} };
    if (wl_window_open) {
        windows[win_count - 1].minimized = 1;
        kprintf("[desktop] '%s' (pid %d) opens MINIMIZED: a Wayland client owns the display\n",
                app_title(a) ? app_title(a) : "?", app_pid_of(a));
    }
}

#define EV_LEFTSHIFT 42
static unsigned desktop_key_to_evdev_shift(int ch, int *need_shift) {
    static const char *r1 = "qwertyuiop", *r2 = "asdfghjkl", *r3 = "zxcvbnm";
    static const unsigned row1[] = { 16,17,18,19,20,21,22,23,24,25 };
    static const unsigned row2[] = { 30,31,32,33,34,35,36,37,38 };
    static const unsigned row3[] = { 44,45,46,47,48,49,50 };
    static const char  *unsh = "1234567890-=[]\\;',./`";
    static const char  *shft = "!@#$%^&*()_+{}|:\"<>?~";
    static const unsigned pun[] = { 2,3,4,5,6,7,8,9,10,11,12,13,26,27,43,39,40,51,52,53,41 };
    int sh = 0;
    int c2 = ch;
    if (ch >= 'A' && ch <= 'Z') { c2 = ch + 32; sh = 1; }
    if (need_shift) *need_shift = sh;
    for (int i = 0; r1[i]; i++) if (r1[i] == c2) return row1[i];
    for (int i = 0; r2[i]; i++) if (r2[i] == c2) return row2[i];
    for (int i = 0; r3[i]; i++) if (r3[i] == c2) return row3[i];
    for (int i = 0; unsh[i]; i++) if (unsh[i] == c2) return pun[i];
    for (int i = 0; shft[i]; i++)
        if (shft[i] == c2) { if (need_shift) *need_shift = 1; return pun[i]; }
    if (c2 == ' ')   return 57;
    if (c2 == '\n')  return 28;
    if (c2 == '\r')  return 28;
    if (c2 == 27)    return 1;
    if (c2 == '\b' || c2 == 127) return 14;
    if (c2 == '\t')  return 15;
    if (c2 >= 0x81 && c2 <= 0x9A) {
        int letter = 'a' + (c2 - 0x81);
        for (int i = 0; r1[i]; i++) if (r1[i] == letter) return row1[i];
        for (int i = 0; r2[i]; i++) if (r2[i] == letter) return row2[i];
        for (int i = 0; r3[i]; i++) if (r3[i] == letter) return row3[i];
    }
    if (c2 == 0x11) return 103;
    if (c2 == 0x12) return 108;
    if (c2 == 0x13) return 105;
    if (c2 == 0x14) return 106;
    if (c2 == 0x01) return 102;
    if (c2 == 0x05) return 107;
    if (c2 == 0x15) return 104;
    if (c2 == 0x16) return 109;
    if (c2 == 0x04) return 111;
    if (c2 == 0x1D) return 59;
    if (c2 == 0x0E) return 60;
    if (c2 == 0x18) return 61;
    if (c2 == 0x0F) return 62;
    if (c2 == 0x10) return 63;
    if (c2 == 0x17) return 64;
    if (c2 == 0x1E) return 65;
    if (c2 == 0x1A) return 66;
    if (c2 == 0x19) return 67;
    if (c2 == 0x0B) return 68;
    if (c2 == 0x0C) return 87;
    if (c2 == 0x1C) return 88;
    return 0;
}

static int wlpid_seen[16], nwlpid_seen;
unsigned long g_dk_keys, g_dk_fwd, g_dk_mot, g_dk_btn;
int g_dk_focus_kind = -2;
static int focus_index(void) {
    for (int i = win_count - 1; i >= 0; i--)
        if (!windows[i].minimized) return i;
    return -1;
}
static void wl_hide_console_for_clients(void) {
    for (int ci = 0; ci < wl_client_count(); ci++) {
        if (!wl_client_used(ci)) continue;
        int pid = wl_client_pid(ci);
        if (pid <= 0) continue;
        int known = 0;
        for (int i = 0; i < nwlpid_seen; i++) if (wlpid_seen[i] == pid) { known = 1; break; }
        if (!known && nwlpid_seen < (int)(sizeof wlpid_seen / sizeof wlpid_seen[0]))
            wlpid_seen[nwlpid_seen++] = pid;
        for (int i = 0; i < win_count; i++) {
            if (windows[i].kind != KIND_APP || !windows[i].app) continue;
            if (app_pid_of((app_t *)windows[i].app) != pid) continue;
            if (windows[i].minimized) continue;
            windows[i].minimized = 1;
            if (!known)
                kprintf("[desktop] pid %d is a Wayland client, so its terminal window is "
                        "minimized -- it draws its own\n", pid);
        }
    }
}
static void wl_window_poll(void) {
    for (int ci = 0; ci < wl_client_count(); ci++) {
        if (win_count >= MAX_WINDOWS) return;
        if (!wl_client_used(ci)) continue;
        int taken = 0;
        for (int i = 0; i < win_count; i++)
            if (windows[i].kind == KIND_WAYLAND && (int)(long)windows[i].app - 1 == ci) { taken = 1; break; }
        if (taken) continue;
        if (!wl_client_window_ready(ci)) continue;
        uint32_t sw2 = 0, sh2 = 0;
        wl_client_extent(ci, &sw2, &sh2);
        if (!sw2 || !sh2) continue;
        spawn_n++;
        int x = 150 + (spawn_n % 6) * 26, y = 60 + (spawn_n % 6) * 26;
        int ww = (int)sw2 + 14, wh = (int)sh2 + TITLEBAR_H + 14;
        if (ww > fb_width() - 8)  ww = fb_width() - 8;
        if (wh > fb_height() - 8) wh = fb_height() - 8;
        if (x + ww > fb_width() - 4)  x = fb_width() - 4 - ww;
        if (y + wh > fb_height() - TASKBAR_H - 4) y = fb_height() - TASKBAR_H - 4 - wh;
        if (x < 2) x = 2;
        if (y < 2) y = 2;
        windows[win_count++] = (window_t){ x, y, ww, wh,
                                           THEME_PANEL, wl_client_title_of(ci), KIND_WAYLAND,
                                           (void *)(long)(ci + 1),
                                           0,0,0,0,0,0,0, 0,{0},0, 0, {0} };
        kprintf("[wl] desktop window for client slot %d: %ux%u at %d,%d "
                "(content origin %d,%d) ('%s')\n",
                ci, sw2, sh2, x, y, x + 6, y + TITLEBAR_H + 6, wl_client_title_of(ci));
        wl_window_open = 1;
    }
}

static int files_editable(const char *name, int len) {
    int dot = -1; for (int i = 0; i < len; i++) if (name[i] == '.') dot = i;
    if (dot < 0) return 0;
    static const char *exts[] = { "TXT","MD","C","H","SH","LOG","CFG","INI","JS","ASM","JSON", 0 };
    for (int i = 0; exts[i]; i++) {
        const char *a = name + dot + 1, *b = exts[i]; int eq = 1;
        while (*a && *b) { char ca = (*a >= 'a' && *a <= 'z') ? *a - 32 : *a; if (ca != *b) { eq = 0; break; } a++; b++; }
        if (eq && !*a && !*b) return 1;
    }
    return 0;
}

static int files_is_image(const char *name, int len) {
    int dot = -1; for (int i = 0; i < len; i++) if (name[i] == '.') dot = i;
    if (dot < 0) return 0;
    static const char *exts[] = { "PNG","BMP","JPG","JPEG","GIF","SVG", 0 };
    for (int i = 0; exts[i]; i++) {
        const char *a = name + dot + 1, *b = exts[i]; int eq = 1;
        while (*a && *b) { char ca = (*a >= 'a' && *a <= 'z') ? *a - 32 : *a; if (ca != *b) { eq = 0; break; } a++; b++; }
        if (eq && !*a && !*b) return 1;
    }
    return 0;
}

static void files_key(window_t *w, int k) {
    vfs_dirent *e; int n = files_list_cached(FCWD(w), &e, 0);

    if (w->editing) {
        if (k == 27) { w->editing = 0; return; }
        if (k == '\n' || k == '\r') {
            w->editbuf[w->editlen] = 0;
            if (w->editlen > 0) {
                if (w->editing == 1) {
                    if (n > 0 && w->fsel >= 0 && w->fsel < n) {
                        char old[64]; int p = 0;
                        for (int j = 0; e[w->fsel].name[j] && p < (int)sizeof(old) - 1; j++) old[p++] = e[w->fsel].name[j];
                        if (p > 0 && old[p-1] == '/') p--;
                        old[p] = 0;
                        char oa[160]; files_abspath(w, old, oa, sizeof oa);
                        vfs_rename(oa, w->editbuf);
                    }
                } else {
                    char na[160]; files_abspath(w, w->editbuf, na, sizeof na);
                    vfs_mkdir(na);
                }
            }
            w->editing = 0;
            n = files_list_cached(FCWD(w), &e, 1);
            if (w->fsel >= n) w->fsel = n - 1;
            if (w->fsel < 0)  w->fsel = 0;
            return;
        }
        if (k == 8 || k == 0x7F) {
            if (w->editlen > 0) w->editbuf[--w->editlen] = 0;
            return;
        }
        if (k >= ' ' && k < 0x7F && w->editlen < 12) {
            char c = (k >= 'a' && k <= 'z') ? (char)(k - 32) : (char)k;
            w->editbuf[w->editlen++] = c;
            w->editbuf[w->editlen] = 0;
        }
        return;
    }

    if (k == 8) { fcwd_ascend(w); files_list_cached(FCWD(w), &e, 1); w->fsel = 0; w->fconfirm = 0; return; }
    if (k == 'n') { w->editbuf[0] = 0; w->editlen = 0; w->editing = 2; w->fconfirm = 0; return; }
    if (k == 'v' && files_clip[0]) {
        const char *base = files_clip; for (const char *t = files_clip; *t; t++) if (*t == '/') base = t + 1;
        char dst[160]; files_abspath(w, base, dst, sizeof dst);
        if (!path_eq(dst, files_clip)) {
            if (files_copy(files_clip, dst) == 0 && files_clip_move) vfs_remove(files_clip);
        }
        files_clip[0] = 0;
        files_list_cached(FCWD(w), &e, 1); w->fsel = 0; w->fconfirm = 0;
        return;
    }

    if (n <= 0) { w->fconfirm = 0; return; }
    if (w->fsel >= n) w->fsel = n - 1;
    if (w->fsel < 0)  w->fsel = 0;

    if (w->fconfirm) {
        if (k == 'd' || k == 'y' || k == 0x7F) {
            char buf[64]; int p = 0;
            for (int j = 0; e[w->fsel].name[j] && p < (int)sizeof(buf) - 1; j++) buf[p++] = e[w->fsel].name[j];
            if (p > 0 && buf[p-1] == '/') p--;
            buf[p] = 0;
            char ba[160]; files_abspath(w, buf, ba, sizeof ba);
            vfs_remove(ba);
            w->fconfirm = 0;
            n = files_list_cached(FCWD(w), &e, 1);
            if (w->fsel >= n) w->fsel = n - 1;
            if (w->fsel < 0)  w->fsel = 0;
        } else {
            w->fconfirm = 0;
        }
        return;
    }

    if (k == 0x11)       { if (w->fsel > 0)     w->fsel--; }
    else if (k == 0x12)  { if (w->fsel < n - 1) w->fsel++; }
    else if (k == 'd' || k == 0x7F) {
        w->fconfirm = 1;
    }
    else if (k == 'w') {
        const char *name = e[w->fsel].name;
        int len = 0; while (name[len]) len++;
        if (len > 0 && files_is_image(name, len)) {
            char wa[160]; files_abspath(w, name, wa, sizeof wa);
            desktop_set_wallpaper(wa);
        }
    }
    else if (k == 'c' || k == 'x') {
        const char *name = e[w->fsel].name;
        int len = 0; while (name[len]) len++;
        if (len > 0 && name[len-1] != '/') {
            files_abspath(w, name, files_clip, sizeof files_clip);
            files_clip_move = (k == 'x');
        }
    }
    else if (k == 'r') {
        int p = 0;
        for (int j = 0; e[w->fsel].name[j] && p < 12; j++) w->editbuf[p++] = e[w->fsel].name[j];
        if (p > 0 && w->editbuf[p-1] == '/') p--;
        w->editbuf[p] = 0; w->editlen = p;
        w->editing = 1;
    }
    else if (k == 'o' || k == 'O') {
        g_fsort = (g_fsort + 1) % 3; w->fsel = 0;
    }
    else if (k == '\n' || k == '\r') {
        const char *name = e[w->fsel].name;
        int len = 0; while (name[len]) len++;
        if (len > 0 && name[len-1] == '/') {
            char d[64]; int p = 0;
            for (int j = 0; j < len - 1 && p < (int)sizeof(d) - 1; j++) d[p++] = name[j];
            d[p] = 0;
            fcwd_descend(w, d); n = files_list_cached(FCWD(w), &e, 1); w->fsel = 0;
        } else if (len > 0) {
            char ap[160]; files_abspath(w, name, ap, sizeof ap);
            if (files_editable(name, len)) {
                app_spawn_named_arg("editor", ap);
            } else if (files_is_image(name, len)) {
                app_spawn_named_arg("imgview", ap);
            } else {
                char url[168]; int p = 0; const char *pre = "file:";
                while (*pre) url[p++] = *pre++;
                for (int j = 0; ap[j] && p < (int)sizeof(url) - 1; j++) url[p++] = ap[j];
                url[p] = 0;
                app_spawn_named_arg("webview", url);
            }
        }
    }
}

static void files_click(window_t *w, int my) {
    vfs_dirent *e; int n = files_list_cached(FCWD(w), &e, 0);
    if (n <= 0) return;
    int by = w->y + TITLEBAR_H + 8;
    int rows = (w->h - TITLEBAR_H - 66) / 18; if (rows < 1) rows = 1;
    int top = (w->fsel >= rows) ? w->fsel - rows + 1 : 0;
    if (my < by + 38) return;
    int row = top + (my - (by + 38)) / 18;
    if (row < 0 || row >= n) return;
    w->fsel = row;
    files_key(w, '\n');
}

static void spawn_app(int kind, const char *prog) {
    if (kind == KIND_APP)     { app_spawn_named(prog); return; }
    if (kind == KIND_POWEROFF) { acpi_poweroff(); return; }
    if (kind == KIND_REBOOT)   { acpi_reboot();   return; }
    if (win_count >= MAX_WINDOWS) return;
    spawn_n++;
    int x = 150 + (spawn_n % 6) * 26, y = 60 + (spawn_n % 6) * 26;
    window_t w = { 0 };
    w.x = x; w.y = y; w.kind = kind;
    switch (kind) {
    case KIND_FILES:   w.w=500; w.h=200; w.body=THEME_PANEL; w.title="Files";   break;
    case KIND_WELCOME: w.w=360; w.h=290; w.body=THEME_PANEL; w.title="Welcome"; break;
    case KIND_ABOUT:   w.w=300; w.h=196; w.body=THEME_PANEL; w.title="About";   break;
    case KIND_SYSMON:  w.w=320; w.h=272; w.body=THEME_PANEL; w.title="System Info"; break;
    default:           w.w=240; w.h=150; w.body=THEME_PANEL; w.title="Window";  break;
    }
    windows[win_count++] = w;
}

static int in_rect(int px, int py, int x, int y, int w, int h) {
    return px >= x && px < x + w && py >= y && py < y + h;
}

void desktop_run(void) {
    task_set_nice(-20);

    console_gfx_release();
    screen_w = fb_width();
    screen_h = fb_height();
    backbuffer = kmalloc((size_t)screen_w * screen_h * 4);
    scenebuf   = kmalloc((size_t)screen_w * screen_h * 4);
    fb_set_target(backbuffer);
    load_wallpaper();
    start_y = screen_h - TASKBAR_H + 5;

    {
        int m = screen_w / 24;
        int colw = screen_w * 30 / 100;
        int usable = screen_h - TASKBAR_H - m * 2;
        int wel_h = 290 + TITLEBAR_H;
        if (wel_h > usable / 2) wel_h = usable / 2;
        windows[win_count++] = (window_t){ m, m, colw, wel_h, THEME_PANEL, "Welcome", KIND_WELCOME, 0, 0,0,0,0,0,0,0, 0,{0},0, 0, {0} };
        windows[win_count++] = (window_t){ m, m + wel_h + m / 2, colw, usable - wel_h - m / 2,
                                           THEME_PANEL, "Files", KIND_FILES, 0, 0,0,0,0,0,0,0, 0,{0},0, 0, {0} };
    }
    if (app_spawn_named("shell") != 0)
        kprintf("[desktop] the SHELL DID NOT START -- there will be no terminal window\n");

    int dragging = -1, resizing = -1, gdx = 0, gdy = 0;
    int selecting = -1;
    int sbdrag = -1;
    int prev_btn = 0, prev_x = -1, prev_y = -1;
    uint64_t last_sec = (uint64_t)-1;
    uint64_t last_tb_click = 0; int last_tb_x = -100, last_tb_y = -100;
    uint64_t last_body_click = 0; int last_body_x = -100, last_body_y = -100;
    int drag_ox = 0, drag_oy = 0;

    render_scene();
    present_frame();
    for (;;) {
        app_stall_watchdog();
        app_net_stall_watch();
        int dirty = 0;
        usb_tablet_poll();
        usb_kbd_poll();

        app_t *na;
        while (win_count < MAX_WINDOWS && (na = app_take_pending())) { make_app_window(na); dirty = 1; }
        { int before = win_count; wl_window_poll(); if (win_count != before) dirty = 1; }
        int wl_only = 0;
        if (wl_content_dirty()) {
            if (win_count > 0) wl_only = 1; else dirty = 1;
        }
        { int nb = nwlpid_seen; wl_hide_console_for_clients(); if (nwlpid_seen != nb) dirty = 1; }

        char burl[160];
        while (app_take_browse(burl, sizeof(burl))) { app_spawn_named_arg("webview", burl); dirty = 1; }


        for (int i = 0; i < win_count; i++)
            if (windows[i].kind == KIND_APP && windows[i].app) {
                if (app_dirty_clear((app_t *)windows[i].app)) dirty = 1;
                uint32_t *cb; int gw, gh;
                if (app_gfx_get((app_t *)windows[i].app, &cb, &gw, &gh)) {
                    int s = gfx_scale(gw, gh), dw = s * gw + 12, dh = s * gh + TITLEBAR_H + 12;
                    if (windows[i].w != dw || windows[i].h != dh) {
                        windows[i].w = dw; windows[i].h = dh;
                        if (windows[i].x + dw > screen_w) windows[i].x = screen_w - dw;
                        if (windows[i].y + dh > screen_h - TASKBAR_H) windows[i].y = screen_h - TASKBAR_H - dh;
                        if (windows[i].x < 0) windows[i].x = 0;
                        if (windows[i].y < 0) windows[i].y = 0;
                        dirty = 1;
                    }
                }
            }

        {
            int ev;
            while ((ev = input_pop_raw()) >= 0) {
                window_t *top = (win_count > 0) ? &windows[win_count - 1] : 0;
                int rawmode = top && !top->minimized && top->kind == KIND_APP &&
                              top->app && app_get_rawkb((app_t *)top->app);
                int code = ev & 0x7F, rel = (ev & 0x100) != 0;
                if (code == 0x38)                    alt_down   = !rel;
                else if (code == 0x2A || code == 0x36) shift_down = !rel;
                else if (code == 0x1D)                 ctrl_down  = !rel;

                if (shift_down && !rel &&
                    ((ctrl_down && alt_down && (code == 0x4B || code == 0x4D)) ||
                     (super_down && code >= 0x02 && code <= 0x02 + WS_N - 1))) {
                    int to;
                    if (super_down && code >= 0x02 && code <= 0x02 + WS_N - 1) {
                        super_used = 1;
                        to = code - 0x02;
                    } else {
                        to = (code == 0x4B) ? (cur_ws + WS_N - 1) % WS_N : (cur_ws + 1) % WS_N;
                    }
                    move_focused_to_ws(to);
                    close_overlays();
                    dragging = resizing = selecting = sbdrag = -1;
                    dirty = 1;
                    continue;
                }
                if (ctrl_down && alt_down && !rel && (code == 0x4B || code == 0x4D)) {
                    int to = (code == 0x4B) ? (cur_ws + WS_N - 1) % WS_N : (cur_ws + 1) % WS_N;
                    switch_ws(to);
                    close_overlays();
                    dragging = resizing = selecting = sbdrag = -1;
                    dirty = 1;
                    continue;
                }
                if (super_down && !rel && code >= 0x02 && code <= 0x02 + WS_N - 1) {
                    super_used = 1;
                    switch_ws(code - 0x02);
                    close_overlays();
                    dragging = resizing = selecting = sbdrag = -1;
                    dirty = 1;
                    continue;
                }

                if (code == 0x0F && !rel && alt_down) {
                    if (win_count > 1) {
                        if (!sw_open) {
                            close_overlays();
                            sw_open = 1; sw_alt = 1;
                            sw_sel = win_count - 1;
                        }
                        sw_sel = shift_down ? (sw_sel + 1) % win_count
                                            : (sw_sel + win_count - 1) % win_count;
                        dirty = 1;
                    }
                    continue;
                }
                if (code == 0x3E && !rel && alt_down) {
                    if (ctx_open) ctx_open = 0;
                    if (close_focused_window()) {
                        dragging = resizing = selecting = sbdrag = -1;
                        dirty = 1;
                    }
                    continue;
                }
                if (code == 0x5B) {
                    if (!rel) { super_down = 1; super_used = 0; }
                    else {
                        super_down = 0;
                        if (!super_used) {
                            int o = menu_open; close_overlays(); menu_open = !o; menu_sel = 0;
                            dirty = 1;
                        }
                    }
                    continue;
                }
                if (super_down && !rel &&
                    (code == 0x4B || code == 0x4D || code == 0x48 || code == 0x50)) {
                    super_used = 1;
                    if (win_count > 0) {
                        int fi = win_count - 1;
                        if (code == 0x4B)      snap_window(fi, 0);
                        else if (code == 0x4D) snap_window(fi, 1);
                        else if (code == 0x48) toggle_maximize(fi);
                        else {
                            int vis = 0;
                            for (int i = 0; i < win_count; i++) if (!windows[i].minimized) vis++;
                            if (vis > 1) { windows[fi].minimized = 1; sink_window(fi); }
                        }
                        dragging = resizing = selecting = sbdrag = -1;
                        dirty = 1;
                    }
                    continue;
                }
                if (code == 0x38 && rel && sw_open && sw_alt) {
                    if (sw_sel >= win_count) sw_sel = win_count - 1;
                    if (sw_sel < 0) { sw_open = sw_alt = 0; continue; }
                    raise_window(sw_sel);
                    dragging = resizing = selecting = sbdrag = -1;
                    sw_open = sw_alt = 0;
                    dirty = 1;
                    continue;
                }
                if (rawmode) app_key_raw((app_t *)top->app, (unsigned short)ev);
            }
        }

        int k;
        while ((k = input_trygetchar()) >= 0) {
            if (ctx_open) {
                if (k == 27) { ctx_open = 0; dirty = 1; }
                continue;
            }
            if (alt_down && (k == '\t' || k == 0x9B || k == 0x0F)) continue;
            if (super_down && k >= '1' && k <= '9') continue;
            if ((super_down || (ctrl_down && alt_down)) && k >= 0x11 && k <= 0x14) continue;
            int fk_to_client = 0;
            if (!super_down) switch (k) {
            case 0x1D: case 0x0E: case 0x18: case 0x0F: case 0x10:
            case 0x17: case 0x1E: case 0x1A: case 0x19: case 0x1C: {
                int fi2 = focus_index();
                if (fi2 >= 0 && windows[fi2].kind == KIND_WAYLAND) fk_to_client = 1;
                break; }
            default: break;
            }
            if (!fk_to_client && k == 0x1D) {
                int o = help_open; close_overlays(); help_open = !o; dirty = 1;
                continue;
            }
            if (help_open) {
                if (k == 27) { help_open = 0; dirty = 1; }
                continue;
            }
            if (!fk_to_client && k == 0x1E) {
                int o = sw_open; close_overlays(); sw_open = !o;
                sw_alt = 0;
                if (sw_open) sw_sel = win_count - 1;
                dirty = 1;
                continue;
            }
            if (sw_open) {
                if (win_count > 0) {
                    if (k == 0x11 || k == 0x13)      sw_sel = (sw_sel + win_count - 1) % win_count;
                    else if (k == 0x12 || k == 0x14) sw_sel = (sw_sel + 1) % win_count;
                    else if (k == '\n' || k == '\r') {
                        raise_window(sw_sel);
                        dragging = resizing = selecting = sbdrag = -1;
                        sw_open = 0;
                    }
                    else if (k == 27) sw_open = 0;
                } else sw_open = 0;
                dirty = 1;
                continue;
            }
            if (!fk_to_client && k == 0x19) {
                int o = menu_open; close_overlays(); menu_open = !o; menu_sel = 0; dirty = 1;
                continue;
            }
            if (menu_open) {
                if (k == 0x11) { menu_sel = (menu_sel + MENU_N - 1) % MENU_N; dirty = 1; }
                else if (k == 0x12) { menu_sel = (menu_sel + 1) % MENU_N; dirty = 1; }
                else if (k == 0x13) { menu_sel = (menu_sel + MENU_N - MENU_PERCOL) % MENU_N; dirty = 1; }
                else if (k == 0x14) { menu_sel = (menu_sel + MENU_PERCOL) % MENU_N; dirty = 1; }
                else if (k == '\n' || k == '\r') { int s = menu_sel; menu_open = 0; dirty = 1;
                                                   spawn_app(menu[s].kind, menu[s].prog); }
                else if (k == 27) { menu_open = 0; dirty = 1; }
                else if ((k >= 'a' && k <= 'z') || (k >= 'A' && k <= 'Z') || (k >= '0' && k <= '9')) {
                    int c = lc_ascii(k);
                    for (int n = 1; n <= MENU_N; n++) {
                        int j = (menu_sel + n) % MENU_N;
                        if (lc_ascii(menu[j].label[0]) == c) { menu_sel = j; dirty = 1; break; }
                    }
                }
                continue;
            }
            if (!fk_to_client && k == 0x0E) {
                if (win_count > 1) { raise_window(0); dragging = resizing = selecting = sbdrag = -1; dirty = 1; }
                continue;
            }
            if (!fk_to_client && k == 0x0F) {
                if (win_count > 0) { toggle_maximize(win_count - 1); dirty = 1; }
                continue;
            }
            if (!fk_to_client && k == 0x18) {
                int vis = 0;
                for (int i = 0; i < win_count; i++) if (!windows[i].minimized) vis++;
                if (vis > 1) {
                    windows[win_count - 1].minimized = 1;
                    sink_window(win_count - 1);
                    dragging = resizing = selecting = sbdrag = -1;
                    dirty = 1;
                }
                continue;
            }
            if (!fk_to_client && (k == 0x10 || k == 0x17)) {
                if (win_count > 0) { snap_window(win_count - 1, k == 0x17); dirty = 1; }
                continue;
            }
            if (!fk_to_client && k == 0x1A) {
                if (close_focused_window()) {
                    dragging = resizing = selecting = sbdrag = -1; dirty = 1;
                }
                continue;
            }
            if (!fk_to_client && k == 0x1C) {
                static int shot_n;
                char name[16]; int q = 0;
                name[q++]='S'; name[q++]='H'; name[q++]='O'; name[q++]='T';
                int n = shot_n;
                if (n >= 100) name[q++] = (char)('0' + (n/100)%10);
                if (n >= 10)  name[q++] = (char)('0' + (n/10)%10);
                name[q++] = (char)('0' + n%10);
                name[q++]='.'; name[q++]='P'; name[q++]='N'; name[q++]='G'; name[q]=0;
                if (fb_save_png(name) == 0) { beep(1800, 30); if (shot_n < 999) shot_n++; }
                continue;
            }
            g_dk_keys++;
            int fi = focus_index();
            g_dk_focus_kind = (fi >= 0) ? (int)windows[fi].kind : -1;
            if (fi >= 0 && windows[fi].kind == KIND_WAYLAND)
                wl_set_focus_client((int)(long)windows[fi].app - 1);
            if (fi >= 0) {
                window_t *top = &windows[fi];
                if (top->kind == KIND_APP && top->app) { app_sel_clear((app_t *)top->app); app_key((app_t *)top->app, (char)k); dirty = 1; }
                else if (top->kind == KIND_FILES) { files_key(top, k); dirty = 1; }
                else if (top->kind == KIND_WAYLAND) {
                    g_dk_fwd++;
                    int nsh = 0;
                    unsigned ev = desktop_key_to_evdev_shift(k, &nsh);
                    if (!ev) {
                        static int moaned;
                        if (moaned < 8) { moaned++;
                            kprintf("[desktop] key %d has no evdev mapping -- NOT forwarded\n", k); }
                    } else {
                        int m_ctrl = ctrl_down, m_alt = alt_down, m_super = super_down;
                        if (m_ctrl)  wl_post_key(29, 1);
                        if (m_alt)   wl_post_key(56, 1);
                        if (m_super) wl_post_key(125, 1);
                        if (nsh) wl_post_key(EV_LEFTSHIFT, 1);
                        wl_post_key(ev, 1);
                        wl_post_key(ev, 0);
                        if (nsh) wl_post_key(EV_LEFTSHIFT, 0);
                        if (m_super) wl_post_key(125, 0);
                        if (m_alt)   wl_post_key(56, 0);
                        if (m_ctrl)  wl_post_key(29, 0);
                    }
                }
            }
        }

        int mx = mouse_x(), my = mouse_y(), btn = mouse_buttons(), left = btn & 1;

        int rdx, rdy; mouse_read_rel(&rdx, &rdy);
        int fmi = focus_index();
        if (fmi >= 0) {
            window_t *fw = &windows[fmi];
            uint32_t *cb; int gw, gh;
            if (!fw->minimized && fw->kind == KIND_APP && fw->app &&
                app_gfx_get((app_t *)fw->app, &cb, &gw, &gh)) {
                int s = gfx_scale(gw, gh);
                int rx = (mx - (fw->x + 6)) / s, ry = (my - (fw->y + TITLEBAR_H + 6)) / s;
                if (rx < 0 || ry < 0 || rx >= gw || ry >= gh) { rx = -1; ry = -1; }
                app_set_mouse((app_t *)fw->app, rx, ry, btn);
                app_add_mouse_rel((app_t *)fw->app, rdx, rdy);
            }
            if (!fw->minimized && fw->kind == KIND_WAYLAND)
                wl_set_focus_client((int)(long)fw->app - 1);
        }

        {
            static int ptr_ci = -1;
            window_t *hw = 0;
            for (int i = win_count - 1; i >= 0; i--) {
                window_t *w = &windows[i];
                if (w->minimized || !in_rect(mx, my, w->x, w->y, w->w, w->h)) continue;
                hw = w; break;
            }
            int over = 0;
            if (hw && hw->kind == KIND_WAYLAND && !menu_open && !help_open) {
                int sw3 = hw->w - 14, sh3 = hw->h - TITLEBAR_H - 14;
                int rx = mx - (hw->x + 6), ry = my - (hw->y + TITLEBAR_H + 6);
                if (rx >= 0 && ry >= 0 && rx < sw3 && ry < sh3) {
                    int ci = (int)(long)hw->app - 1;
                    over = 1;
                    if (ci != ptr_ci) {
                        if (ptr_ci >= 0) wl_post_pointer_leave();
                        wl_set_pointer_client(ci);
                        ptr_ci = ci;
                    }
                    if (mx != prev_x || my != prev_y) { g_dk_mot++; wl_post_motion(rx, ry); }
                    if ((btn & 1) != (prev_btn & 1)) { g_dk_btn++; wl_post_button(rx, ry, 0x110, btn & 1); }
                    if ((btn & 2) != (prev_btn & 2)) wl_post_button(rx, ry, 0x111, (btn & 2) ? 1 : 0);
                }
            }
            if (!over && ptr_ci >= 0) {
                wl_post_pointer_leave();
                wl_set_pointer_client(-1);
                ptr_ci = -1;
            }
        }

        int wheel = mouse_read_wheel();
        if (wheel && !menu_open && !help_open) {
            int up = wheel > 0, ticks = up ? wheel : -wheel;
            if (ticks > 8) ticks = 8;
            for (int i = win_count - 1; i >= 0; i--) {
                window_t *w = &windows[i];
                if (w->minimized || !in_rect(mx, my, w->x, w->y, w->w, w->h)) continue;
                if (w->kind == KIND_WAYLAND) {
                    int rx = mx - (w->x + 6), ry = my - (w->y + TITLEBAR_H + 6);
                    if (rx < 0) rx = 0;
                    if (ry < 0) ry = 0;
                    wl_post_axis(rx, ry, up ? -ticks : ticks);
                } else if (w->kind == KIND_APP && w->app) {
                    uint32_t *cb; int gw, gh;
                    if (!app_gfx_get((app_t *)w->app, &cb, &gw, &gh)) {
                        if (app_caret_hidden((app_t *)w->app))
                            for (int t = 0; t < ticks * 3; t++) app_key((app_t *)w->app, up ? 0x11 : 0x12);
                        else
                            for (int t = 0; t < ticks; t++) app_key((app_t *)w->app, up ? 0x15 : 0x16);
                        dirty = 1;
                    }
                }
                break;
            }
        }

        if ((btn & 4) && !(prev_btn & 4)) {
            for (int i = win_count - 1; i >= 0; i--) {
                window_t *w = &windows[i];
                if (w->minimized || !in_rect(mx, my, w->x, w->y, w->w, w->h)) continue;
                if (w->kind == KIND_APP && w->app) {
                    uint32_t *cb; int gw, gh;
                    if (!app_gfx_get((app_t *)w->app, &cb, &gw, &gh)) { app_paste((app_t *)w->app); dirty = 1; }
                }
                break;
            }
        }

        if ((btn & 2) && !(prev_btn & 2)) {
            if (ctx_open || menu_open || help_open || sw_open) {
                close_overlays(); dirty = 1;
            } else {
                int hit = 0;
                for (int i = win_count - 1; i >= 0; i--) {
                    window_t *w = &windows[i];
                    if (w->minimized || !in_rect(mx, my, w->x, w->y, w->w, w->h)) continue;
                    hit = 1;
                    if (my < w->y + TITLEBAR_H) {
                        raise_window(i);
                        dragging = resizing = selecting = sbdrag = -1;
                        ctx_kind = 0;
                        ctx_win = win_count - 1;
                        int ch = ctx_nrows() * CTX_ROW_H + 4, cw = ctx_w();
                        ctx_x = mx; if (ctx_x > screen_w - cw) ctx_x = screen_w - cw; if (ctx_x < 0) ctx_x = 0;
                        ctx_y = my; if (ctx_y > screen_h - TASKBAR_H - ch) ctx_y = screen_h - TASKBAR_H - ch; if (ctx_y < 0) ctx_y = 0;
                        ctx_open = 1; dirty = 1;
                    }
                    break;
                }
                if (!hit && my < screen_h - TASKBAR_H) {
                    ctx_kind = 1; ctx_win = -1;
                    int ch = ctx_nrows() * CTX_ROW_H + 4, cw = ctx_w();
                    ctx_x = mx; if (ctx_x > screen_w - cw) ctx_x = screen_w - cw; if (ctx_x < 0) ctx_x = 0;
                    ctx_y = my; if (ctx_y > screen_h - TASKBAR_H - ch) ctx_y = screen_h - TASKBAR_H - ch; if (ctx_y < 0) ctx_y = 0;
                    ctx_open = 1; dirty = 1;
                }
            }
        }

        if (left && !(prev_btn & 1) && help_open) {
            help_open = 0; dirty = 1;
        } else if (left && !(prev_btn & 1) && ctx_open) {
            int row = ctx_row_at(mx, my), kind = ctx_kind, win = ctx_win;
            ctx_open = 0; dirty = 1;
            if (row >= 0) {
                int reordered = 0;
                if (kind == 1)
                    reordered = ctx_desktop_action(row);
                else if (win >= 0 && win < win_count)
                    reordered = ctx_action(win, row);
                if (reordered)
                    dragging = resizing = selecting = sbdrag = -1;
            }
        } else if (left && !(prev_btn & 1)) {
            int ty = screen_h - TASKBAR_H, mh = MENU_PERCOL*MENU_ITEM_H + 4;
            int mw = MENU_COLS*MENU_W, my0 = ty - mh;
            if (menu_open) {
                if (in_rect(mx, my, start_x, my0, mw, mh)) {
                    int col = (mx - start_x) / MENU_W, row = (my - (my0 + 4)) / MENU_ITEM_H;
                    int idx = col * MENU_PERCOL + row;
                    if (col >= 0 && col < MENU_COLS && row >= 0 && idx >= 0 && idx < MENU_N)
                        spawn_app(menu[idx].kind, menu[idx].prog);
                }
                menu_open = 0; dirty = 1;
            } else if (in_rect(mx, my, start_x, start_y, start_w, start_h)) {
                menu_open = 1; menu_sel = 0; dirty = 1;
            } else if (my >= start_y) {
                int clkx = screen_w - clk_pill_w() - 8;
                if (mx >= clkx) {
                    spawn_app(KIND_APP, "calendar"); dirty = 1;
                } else for (int i = 0; i < win_count; i++) {
                    int cx = TB_CHIPX0 + i * (TB_CHIPW + TB_CHIPGAP);
                    if (cx + TB_CHIPW > chips_right_bound()) break;
                    if (mx >= cx && mx < cx + TB_CHIPW) { raise_window(i); dragging = resizing = selecting = sbdrag = -1; dirty = 1; break; }
                }
            } else {
                for (int i = win_count - 1; i >= 0; i--) {
                    window_t *w = &windows[i];
                    if (w->minimized) continue;
                    if (!in_rect(mx, my, w->x, w->y, w->w, w->h)) continue;
                    if (in_rect(mx, my, w->x + w->w - 21, w->y + 6, 14, 14)) {
                        if (w->kind == KIND_APP && w->app)
                            app_request_kill((app_t *)w->app);
                        else
                            remove_window(i);
                    } else if (in_rect(mx, my, w->x + w->w - GRIP, w->y + w->h - GRIP, GRIP, GRIP)) {
                        raise_window(i); resizing = win_count - 1;
                    } else {
                        raise_window(i);
                        window_t *t = &windows[win_count - 1];
                        if (my < t->y + TITLEBAR_H) {
                            uint64_t now = timer_ticks();
                            int near = (mx - last_tb_x < 8 && last_tb_x - mx < 8 &&
                                        my - last_tb_y < 8 && last_tb_y - my < 8);
                            if (now - last_tb_click < 40 && near) {
                                toggle_maximize(win_count - 1);
                                last_tb_click = 0;
                            } else {
                                dragging = win_count - 1; gdx = mx - t->x; gdy = my - t->y;
                                drag_ox = mx; drag_oy = my;
                                last_tb_click = now; last_tb_x = mx; last_tb_y = my;
                            }
                        }
                        else if (t->kind == KIND_FILES)
                            files_click(t, my);
                        else if (t->kind == KIND_APP && t->app) {
                            uint32_t *cb; int gw, gh;
                            if (!app_gfx_get((app_t *)t->app, &cb, &gw, &gh)) {
                                int px = t->x + 6, py = t->y + TITLEBAR_H + 6;
                                int sbx = px + app_grid_cols((app_t *)t->app) * font_width + 1, trackh = app_grid_rows((app_t *)t->app) * font_height;
                                if (mx >= sbx - 4 && mx <= sbx + 6 && my >= py && my < py + trackh) {
                                    app_scroll_frac((app_t *)t->app, my - py, trackh);
                                    sbdrag = win_count - 1;
                                    dirty = 1; break;
                                }
                                int row = (my - py) / font_height, col = (mx - px) / font_width;
                                uint64_t now = timer_ticks();
                                int near = (mx - last_body_x < 8 && last_body_x - mx < 8 &&
                                            my - last_body_y < 8 && last_body_y - my < 8);
                                if (now - last_body_click < 40 && near) {
                                    app_sel_word((app_t *)t->app, row, col);
                                    selecting = -1; last_body_click = 0;
                                } else {
                                    app_sel_begin((app_t *)t->app, row, col);
                                    selecting = win_count - 1;
                                    last_body_click = now; last_body_x = mx; last_body_y = my;
                                }
                            }
                        }
                    }
                    dirty = 1; break;
                }
            }
        } else if (!left && (prev_btn & 1)) {
            if (dragging >= 0) {
                int moved = (mx - drag_ox > 3 || drag_ox - mx > 3 ||
                             my - drag_oy > 3 || drag_oy - my > 3);
                if (moved) {
                    switch (snap_zone_at(mx, my)) {
                        case SNAP_MAX:   if (!windows[dragging].maximized) toggle_maximize(dragging); break;
                        case SNAP_LEFT:  snap_window(dragging, 0); break;
                        case SNAP_RIGHT: snap_window(dragging, 1); break;
                        default: break;
                    }
                }
            }
            if (snap_hint != SNAP_NONE) { snap_hint = SNAP_NONE; dirty = 1; }
            if (selecting >= 0) {
                app_sel_commit((app_t *)windows[selecting].app); selecting = -1; dirty = 1;
            }
            dragging = resizing = selecting = sbdrag = -1; dirty = 1;
        }

        if (sbdrag >= 0 && left) {
            window_t *w = &windows[sbdrag];
            int py = w->y + TITLEBAR_H + 6, trackh = app_grid_rows((app_t *)w->app) * font_height;
            app_scroll_frac((app_t *)w->app, my - py, trackh);
            dirty = 1;
        }
        if (selecting >= 0 && left) {
            window_t *w = &windows[selecting];
            int px = w->x + 6, py = w->y + TITLEBAR_H + 6;
            app_sel_extend((app_t *)w->app, (my - py) / font_height, (mx - px) / font_width);
            dirty = 1;
        }
        if (dragging >= 0 && left) {
            int moved = (mx - drag_ox > 3 || drag_ox - mx > 3 ||
                         my - drag_oy > 3 || drag_oy - my > 3);
            if (moved) {
                window_t *w = &windows[dragging];
                if (w->maximized) {
                    toggle_maximize(dragging);
                    gdx = w->w / 2; gdy = TITLEBAR_H / 2;
                }
                w->x = mx - gdx; w->y = my - gdy;
                if (w->y < 0) w->y = 0;
                else if (w->y > screen_h - TASKBAR_H - TITLEBAR_H) w->y = screen_h - TASKBAR_H - TITLEBAR_H;

                int z = snap_zone_at(mx, my);
                if (z != snap_hint) { snap_hint = z; dirty = 1; }
            }
        }
        if (dragging < 0 && snap_hint != SNAP_NONE) { snap_hint = SNAP_NONE; dirty = 1; }

        if (resizing >= 0 && left) {
            window_t *w = &windows[resizing];
            int mw, mh; win_min(w, &mw, &mh);
            int nw = mx - w->x, nh = my - w->y;
            w->w = nw < mw ? mw : nw; w->h = nh < mh ? mh : nh;
            w->maximized = 0;
        }

        for (int i = win_count - 1; i >= 0; i--)
            if (windows[i].kind == KIND_APP && !app_alive((app_t *)windows[i].app)) {
                if (!app_reap((app_t *)windows[i].app)) continue;
                remove_window(i); dirty = 1;
                dragging = resizing = selecting = sbdrag = -1;
                if (ctx_open) ctx_open = 0;
                if (sw_open && sw_sel >= win_count) sw_sel = win_count - 1;
            }

        for (int i = 0; i < app_slot_max(); i++) {
            app_t *a = app_exited_slot(i);
            if (!a) continue;
            int owned = 0;
            for (int w = 0; w < win_count && !owned; w++)
                if (windows[w].kind == KIND_APP && (app_t *)windows[w].app == a) owned = 1;
            if (!owned && app_reap(a)) dirty = 1;
        }

        uint64_t sec = timer_ticks() / timer_hz();
        int clock_tick = (sec != last_sec);
        if (clock_tick) last_sec = sec;
        if (wallpaper_repaint) { wallpaper_repaint = 0; dirty = 1; }
        int moved = (mx != prev_x || my != prev_y || btn != prev_btn);
        if (moved && (dragging >= 0 || resizing >= 0)) dirty = 1;
        if (clock_tick && win_count > 0 && windows[win_count - 1].kind == KIND_APP &&
            app_shows_caret((app_t *)windows[win_count - 1].app))
            dirty = 1;

        if (!dirty && wl_only) {
            if (!g_pf_t0) g_pf_t0 = timer_ms();
            uint64_t p0 = rdtsc_now();
            fb_set_target(scenebuf);
            for (int i = 0; i < win_count; i++) {
                if (windows[i].minimized) continue;
                int is_wl = (windows[i].kind == KIND_WAYLAND);
                int above_wl = 0;
                for (int j = 0; j < i; j++)
                    if (windows[j].kind == KIND_WAYLAND && !windows[j].minimized &&
                        rects_overlap(windows[i].x, windows[i].y, windows[i].w, windows[i].h,
                                      windows[j].x, windows[j].y, windows[j].w, windows[j].h))
                        above_wl = 1;
                if (is_wl || above_wl) draw_window(&windows[i], i == win_count - 1);
            }
            uint64_t p1 = rdtsc_now();
            present_frame();
            uint64_t p2 = rdtsc_now();
            g_pf_draw += p1 - p0; g_pf_pres += p2 - p1; g_pf_n++;
            if (g_pf_n == 300) {
                unsigned long now = timer_ms();
                unsigned long dt = g_pf_t0 && now > g_pf_t0 ? now - g_pf_t0 : 0;
                kprintf("[frame] PARTIAL (client content only): 300 in %lu ms = %lu fps, "
                        "draw %lu Mcyc, present %lu Mcyc\n",
                        dt, dt ? 300000ul / dt : 0,
                        (unsigned long)(g_pf_draw / 1000000),
                        (unsigned long)(g_pf_pres / 1000000));
                g_pf_n = 0; g_pf_draw = 0; g_pf_pres = 0; g_pf_t0 = now;
            }
        }
        if (dirty) {
            if (!g_fr_t0) g_fr_t0 = timer_ms();
            uint64_t t0 = rdtsc_now();
            render_scene();
            uint64_t t1 = rdtsc_now();
            present_frame();
            uint64_t t2 = rdtsc_now();
            g_fr_render += t1 - t0; g_fr_present += t2 - t1; g_fr_n++;
            if (g_fr_n == 300) {
                unsigned long now = timer_ms();
                unsigned long dt = g_fr_t0 && now > g_fr_t0 ? now - g_fr_t0 : 0;
                kprintf("[frame] 300 frames in %lu ms = %lu fps: render %lu Mcyc, "
                        "present %lu Mcyc (%lu%% of the frame is the scene draw)\n",
                        dt, dt ? 300000ul / dt : 0,
                        (unsigned long)(g_fr_render / 1000000),
                        (unsigned long)(g_fr_present / 1000000),
                        (unsigned long)(g_fr_render * 100 /
                                        (g_fr_render + g_fr_present + 1)));
                g_fr_n = 0; g_fr_render = 0; g_fr_present = 0; g_fr_t0 = now;
            }
        }

        else if (clock_tick) {
            int clkw = clk_pill_w(), clkx = screen_w - clkw - 8, ty = screen_h - TASKBAR_H;
            int cw = mouse_cursor_w(), ch = mouse_cursor_h();
            if (cur_px >= 0 && rects_overlap(clkx, ty, clkw, TASKBAR_H, cur_px, cur_py, cw, ch)) {
                render_scene(); present_frame();
            } else {
                present_clock();
                if (moved) present_cursor();
            }
        }
        else if (moved) present_cursor();
        prev_x = mx; prev_y = my; prev_btn = btn;
        idle_hlt();
    }
}
