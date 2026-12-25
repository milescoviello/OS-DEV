// fixed: app.c s/ansi_color(v - 60, 0)/ansi_color(v - 10, 0)/
// fixed: app.c s/a->cy -= oy; cy0 = 0;/a->cy = span; cy0 = 0;/
// fixed: app.c s/pushfq; pop %0; cli/pushfq; pop %0/
// with: fontext
// link: -no-pie -Wl,-z,lazy -Wl,--unresolved-symbols=ignore-all
#include "record.h"
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define fd_set own_fd_set
#define timeval own_timeval
#define timespec own_timespec
#include "app.c"

static task_t self;
static jmp_buf no_more_keys;

task_t *task_self(void) { return &self; }
void task_wake(task_t *task) {}
void task_block(void) { longjmp(no_more_keys, 1); }
void *kmalloc(size_t size) { return malloc(size); }
void kfree(void *memory) { free(memory); }
void kprintf(const char *format, ...) {}
uint64_t timer_ms(void) { return 0; }
unsigned long g_claude_exec_ms;

static const char *const names[] = { "README.TXT", "readme.old", "src/", "sr", "SRC2/", "notes.txt", "Notes/", "a", "ab", "abc" };
int vfs_list(vfs_dirent *out, int most) {
    for (int i = 0; i < 10; i++) memcpy(out[i].name, names[i], strlen(names[i]) + 1);
    return 10;
}

static int add_utf8(char *out, uint32_t point) {
    if (point < 0x80) { out[0] = (char)point; return 1; }
    if (point < 0x800) { out[0] = (char)(0xC0 | point >> 6); out[1] = (char)(0x80 | (point & 63)); return 2; }
    out[0] = (char)(0xE0 | point >> 12); out[1] = (char)(0x80 | (point >> 6 & 63)); out[2] = (char)(0x80 | (point & 63));
    return 3;
}

static int piece(char *out, int has_covers) {
    static const char finals[] = "ABCDEFGHJKLMPSTXdfmnrsu@hlcHHJKmmm";
    static const char controls[] = "\n\n\n\n\r\t\t\b\a\v";
    static const char escapes[] = "78DEMMDE=(\\";
    static const uint32_t starts[] = { 0x2500, 0xA0, 0x2190, 0x2580, 0x41 };
    static const char *const strings[] = { "\x1b]0;title\a", "\x1bPtmux;x\x1b\\", "\x1b_apc\x1b\\", "\x1b]8;;\x1bx\x1b\\", "\x1b[>4;2m", "\x1b[=1c" };
    int len = 0, count;
    switch (rng_below(13)) {
    case 0: case 1: case 2: case 3: case 4:
        count = 1 + (int)rng_below(20);
        while (count--) out[len++] = (char)(32 + rng_below(95));
        return len;
    case 5: case 6:
        out[0] = controls[rng_below(10)];
        return 1;
    case 7: case 8:
        out[len++] = 0x1b; out[len++] = '[';
        count = (int)rng_below(4);
        for (int i = 0; i < count; i++) len += sprintf(out + len, i ? ";%u" : "%u", rng_below(rng_below(3) ? 12 : 110));
        out[len++] = finals[rng_below(34)];
        return len;
    case 9:
        if (rng_below(2)) { unsigned kind = rng_below(2) ? 38 : 48, color = rng_below(300);
          return sprintf(out, "\x1b[%u;5;%um", kind, color); }
        { unsigned kind = rng_below(2) ? 38 : 48, red = rng_below(256), green = rng_below(256), blue = rng_below(256);
          return sprintf(out, "\x1b[1;%u;2;%u;%u;%um", kind, red, green, blue); }
    case 10: {
        static const int modes[] = { 7, 25, 2004, 1, 1049, 1047 };
        int mode = modes[rng_below(has_covers ? 6 : 4)];
        return sprintf(out, "\x1b[?%d%c", mode, rng_below(2) ? 'h' : 'l');
    }
    case 11:
        out[0] = 0x1b; out[1] = escapes[rng_below(11)];
        if (out[1] != '(') return 2;
        if (rng_below(8) == 0) { out[1] = 'c'; return 2; }
        out[2] = 'B';
        return 3;
    default:
        if (rng_below(3) == 0) { const char *string = strings[rng_below(6)]; size_t size = strlen(string); memcpy(out, string, size); return (int)size; }
        { uint32_t start = starts[rng_below(5)]; len = add_utf8(out, start + rng_below(0x60)); }
        return rng_below(8) ? len : 1;
    }
}

static void fold_screen(struct app *a) {
    int view = a->view, look[] = { view, a->sb_count, a->sb_count / 2 };
    for (int i = 0; i < 3; i++) {
        a->view = look[i];
        for (int r = 0; r < a->rows; r++)
            for (int c = 0; c < a->cols; c++) {
                int line = a->sb_count - a->view + r, is_kept = line < a->sb_count;
                fold_number((uint8_t)app_cell(a, r, c));
                fold_number(is_kept ? a->sbcol[line][c] : a->gcol[line - a->sb_count][c]);
                fold_number(is_kept ? 0 : a->gbg[line - a->sb_count][c]);
            }
    }
    a->view = view;
    fold_number(a->cx); fold_number(a->cy); fold_number(a->sb_count); fold_number(view);
    fold_number(a->caret_off); fold_number(a->bracket_paste);
}

static struct app *new_app(int cols, int rows) {
    struct app *a = &apps[0];
    if (a->alt) free(a->alt);
    memset(a, 0, sizeof *a);
    a->used = 1;
    self.proc = (void *)a;
    grid_clear(a);
    app_set_grid(a, cols, rows);
    return a;
}

static void select_some(struct app *a) {
    char text[CLIP_MAX];
    int row = (int)rng_below(70) - 5, column = (int)rng_below(180) - 5;
    clip_set("", 0);
    if (rng_below(2)) app_sel_word(a, row, column);
    else {
        app_sel_begin(a, row, column);
        row = (int)rng_below(70) - 5; column = (int)rng_below(180) - 5;
        app_sel_extend(a, row, column);
        app_sel_commit(a);
    }
    int len = clip_get(text, sizeof text);
    fold(text, (size_t)len);
}

static void screens(void) {
    for (int i = 0; i < 1500; i++) {
        int has_covers = i % 3 != 0;
        int cols = 20 + (int)rng_below(150), rows = 4 + (int)rng_below(56);
        struct app *a = new_app(cols, rows);
        int count = 20 + (int)rng_below(300);
        while (count--) {
            char bytes[128];
            int len = piece(bytes, has_covers), key;
            app_sys_write(bytes, (unsigned)len);
            while ((key = iq_get(a)) >= 0) fold_number(key);
            switch (rng_below(60)) {
            case 0: { int part = (int)rng_below(110) - 5; app_scroll_frac(a, part, 100); break; }
            case 1: select_some(a); break;
            case 2: app_setcolor((int)rng_below(20)); break;
            case 3: if (!has_covers) { cols = a->cols - (int)rng_below(9); rows = a->rows - (int)rng_below(4); app_set_grid(a, cols, rows); } break;
            case 4: if (rng_below(4) == 0) app_sys_clear(); break;
            }
        }
        fold_screen(a);
        if (i % 100 == 99) { char name[32]; sprintf(name, "screens %d", i / 100); record_fold(name); }
    }
}

static int key(void) {
    static const uint8_t controls[] = { 0x7F, 8, 0x11, 0x12, 0x13, 0x13, 0x13, 0x14, 0x81, 0x85, 0x8B, 0x95, 0x97, 0x84, 0x88, 0x82, 0x86, 0x8E, 0x90, 9, 9, 9, 0x8C, 0x9A };
    static const char letters[] = "rsnab R./2";
    switch (rng_below(8)) {
    case 0: case 1: case 2: return controls[rng_below(24)];
    case 3: return 32 + (int)rng_below(95);
    default: return letters[rng_below(10)];
    }
}

static void lines(void) {
    for (int i = 0; i < 1500; i++) {
        int cols = 24 + (int)rng_below(50), rows = 6 + (int)rng_below(18);
        struct app *a = new_app(cols, rows);
        int count = 1 + (int)rng_below(8);
        while (count--) {
            char text[300] = { 0 };
            unsigned room = rng_below(4) ? 300 : 1 + rng_below(40);
            int keys = (int)rng_below(120);
            app_sys_write("\x1b[33m$ \x1b[0m", 11);
            while (keys--) iq_push_raw(a, (char)key());
            iq_push_raw(a, rng_below(12) ? '\n' : (char)0x83);
            if (setjmp(no_more_keys)) break;
            int len = app_sys_read(text, room);
            a->ih = a->it = 0;
            fold_number(len);
            fold(text, (size_t)len);
        }
        fold_screen(a);
        char history[4096];
        int len = app_sys_history(history, sizeof history);
        fold(history, (size_t)len);
        if (i % 100 == 99) { char name[32]; sprintf(name, "lines %d", i / 100); record_fold(name); }
    }
}

int main(void) {
    rng_seed(49);
    screens();
    lines();
    return 0;
}
