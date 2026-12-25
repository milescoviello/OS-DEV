// with: font fontext fb
// newer: f6915b07 desktop.c
// fixed: desktop.c s/pop %0; cli"/pop %0"/
#include "record.h"
#include <sys/wait.h>
#include <unistd.h>
#include <net.h>

typedef struct { uint8_t ip[4], gateway[4], dns[4], mac[6]; int is_leased; } net_settings_t;
net_settings_t net_settings(void);
int fake_save(const char *name);
#define fb_save_png fake_save
#include <desktop.c>
#undef fb_save_png

enum { WIDTH = 900, HEIGHT = 600, STEPS = 150, SESSIONS = 60, PROGRAMS = 4, CLIENTS = 2, PICTURE = 512 };

struct app { int is_used, is_alive, is_dirty, width, height, hides_caret, wants_raw, columns, lines, shown_in; };
struct client { int is_used, is_ready, width, height, pid, x, y, format; };

static struct app programs[PROGRAMS];
static struct client clients[CLIENTS];
static uint32_t display[WIDTH * HEIGHT], picture[PICTURE * PICTURE];
static uint64_t now = 5000;
static int pointer_x = 300, pointer_y = 200, buttons, moved_x, moved_y, wheel, clicks_left;
static int keys[12], raw_keys[4], key_count, raw_count, is_painted, files_changed;
static struct app *started[PROGRAMS];
static int started_count;
static char page[40];

static void note(const char *what, int64_t a, int64_t b, int64_t c) {
    fold(what, strlen(what));
    fold_number(a);
    fold_number(b);
    fold_number(c);
}
static void note_text(const char *what, const char *text) {
    fold(what, strlen(what));
    fold(text, strlen(text));
}
static uint32_t sum_of(const char *text) {
    uint32_t sum = files_changed;
    while (*text) sum = sum * 31 + (uint8_t)*text++;
    return sum;
}
static int number_of(app_t *a) { return (int)(a - programs); }

static void start_program(void) {
    for (int i = 0; i < PROGRAMS; i++) {
        struct app *a = &programs[i];
        if (a->is_used) continue;
        *a = (struct app){ .is_used = 1, .is_alive = 1, .columns = 80, .lines = 25, .shown_in = -1 };
        if (rng_below(3) == 0) { a->width = 40 + rng_below(500); a->height = 30 + rng_below(400); }
        a->hides_caret = rng_below(2);
        a->wants_raw = rng_below(2);
        if (rng_below(8) == 0) a->shown_in = 0;
        started[started_count++] = a;
        return;
    }
}

int app_spawn_named(const char *name) { note_text("start", name); start_program(); return 0; }
int app_spawn_named_arg(const char *name, const char *argument) {
    note_text("start", name);
    note_text("with", argument);
    start_program();
    return 0;
}
app_t *app_take_pending(void) { return started_count ? started[--started_count] : 0; }
app_t *app_out_to_of(app_t *a) { return a->shown_in < 0 ? 0 : &programs[a->shown_in]; }
int app_pid_of(app_t *a) { return 100 + number_of(a); }
const char *app_title(app_t *a) { static const char *titles[] = { "shell", "a program with a long title", "x", "calc" }; return titles[number_of(a)]; }
int app_take_browse(char *out, int max) {
    if (!page[0]) return 0;
    snprintf(out, max, "%s", page);
    page[0] = 0;
    return 1;
}
int app_alive(app_t *a) { return a->is_alive; }
int app_reap(app_t *a) {
    if (now % 3 == 0) return 0;
    note("end", number_of(a), 0, 0);
    a->is_used = a->is_alive = 0;
    return 1;
}
int app_slot_max(void) { return PROGRAMS; }
app_t *app_exited_slot(int i) { return programs[i].is_used && !programs[i].is_alive ? &programs[i] : 0; }
void app_request_kill(app_t *a) { note("stop", number_of(a), 0, 0); a->is_alive = 0; }
int app_dirty_clear(app_t *a) { int was = a->is_dirty; a->is_dirty = 0; return was; }
int app_gfx_get(app_t *a, uint32_t **pixels, int *w, int *h) {
    if (!a->width) return 0;
    *pixels = picture;
    *w = a->width;
    *h = a->height;
    return 1;
}
void app_set_grid(app_t *a, int columns, int lines) { note("grid", number_of(a), columns, lines); a->columns = columns; a->lines = lines; }
int app_grid_cols(app_t *a) { return a->columns; }
int app_grid_rows(app_t *a) { return a->lines; }
int app_cols(void) { return 80; }
int app_rows(void) { return 25; }
void app_render(app_t *a, int x, int y, int is_focused) {
    fb_fill_rect(x, y, a->columns * 8, a->lines * 16, 0x101010 * (number_of(a) + 1));
    fb_text(x + 3, y + 3, app_title(a), is_focused ? 0xFFFFFF : 0x808080, 2);
}
int app_shows_caret(app_t *a) { return !a->hides_caret; }
int app_caret_hidden(app_t *a) { return a->hides_caret; }
int app_get_rawkb(app_t *a) { return a->wants_raw; }
void app_key(app_t *a, char key) { note("key", number_of(a), (uint8_t)key, 0); }
void app_key_raw(app_t *a, unsigned short key) { note("raw key", number_of(a), key, 0); }
void app_set_mouse(app_t *a, int x, int y, int pressed) { note("pointer", x, y, pressed); }
void app_add_mouse_rel(app_t *a, int x, int y) { note("moved", number_of(a), x, y); }
void app_paste(app_t *a) { note("paste", number_of(a), 0, 0); }
void app_sel_begin(app_t *a, int row, int column) { note("select", number_of(a), row, column); }
void app_sel_extend(app_t *a, int row, int column) { note("extend", number_of(a), row, column); }
void app_sel_word(app_t *a, int row, int column) { note("select word", number_of(a), row, column); }
void app_sel_commit(app_t *a) { note("copy", number_of(a), 0, 0); }
void app_sel_clear(app_t *a) { note("deselect", number_of(a), 0, 0); }
void app_scroll_frac(app_t *a, int part, int of) { note("scroll", number_of(a), part, of); }
void app_stall_watchdog(void) {}
void app_net_stall_watch(void) {}

int wl_client_count(void) { return CLIENTS; }
int wl_client_used(int i) { return clients[i].is_used; }
int wl_client_window_ready(int i) { return clients[i].is_ready; }
int wl_client_pid(int i) { return clients[i].pid; }
void wl_client_extent(int i, uint32_t *w, uint32_t *h) { *w = clients[i].width; *h = clients[i].height; }
const char *wl_client_title_of(int i) { static const char *titles[] = { "browser", "a client" }; return titles[i]; }
int wl_client_layers(int i, struct wl_layer *out, int max) {
    struct client *c = &clients[i];
    if (!c->is_used) return 0;
    out[0] = (struct wl_layer){ 0, 0, c->width, c->height, PICTURE * 4, 1, picture };
    out[1] = (struct wl_layer){ c->x, c->y, c->width / 2, c->height / 2, PICTURE * 4, c->format, picture + 100 };
    return 2;
}
int wl_layers(struct wl_layer *out, int max) { abort(); }
int wl_content_dirty(void) { int was = is_painted; is_painted = 0; return was; }
void wl_set_focus_client(int i) { note("focus", i, 0, 0); }
void wl_set_pointer_client(int i) { note("pointer over", i, 0, 0); }
void wl_post_pointer_leave(void) { note("pointer left", 0, 0, 0); }
void wl_post_motion(int x, int y) { note("motion", x, y, 0); }
void wl_post_button(int x, int y, unsigned button, int is_pressed) { note("button", x, y, button * 2 + is_pressed); }
void wl_post_axis(int x, int y, int ticks) { note("wheel", x, y, ticks); }
void wl_post_key(unsigned key, int is_pressed) { note("client key", key, is_pressed, 0); }

int vfs_list_path(const char *path, vfs_dirent *out, int max) {
    static const char *names[] = {
        "NOTES.TXT", "PIC.PNG", "SONG.WAV", "A.C", "B.JS", "DIR/", "SUB/", "RUN.SH", "GAME.NES", "X.GZ", "README",
        "Y.BMP", "PHOTO.JPG", "LOGO.SVG", "L.JPEG", "ANIM.GIF", "TOOL.ELF", "lower.txt", "small.png", "M.MARKDOWN",
        "a-long-name-with-many-characters.html", "old/", "Z.ZIP", "W.LOG",
    };
    uint32_t sum = sum_of(path);
    if (sum % 11 == 3) return -1;
    int count = sum % 40;
    for (int i = 0; i < count; i++) {
        uint32_t mixed = (sum + i) * 2654435761u;
        memset(&out[i], 0, sizeof out[i]);
        snprintf(out[i].name, sizeof out[i].name, "%s", names[mixed % 24]);
        out[i].size = mixed >> (i % 32);
        out[i].date = mixed % 5 ? mixed >> 16 : 0;
        out[i].time = mixed & 0xFFFF;
    }
    return count;
}
long vfs_read(const char *name, void *out, unsigned long most) {
    note_text("read", name);
    uint32_t sum = sum_of(name);
    if (sum % 7 == 0) return -1;
    memset(out, sum, sum % 5000);
    return sum % 5000;
}
long vfs_write(const char *name, const void *data, unsigned long size) {
    note_text("write", name);
    fold(data, size);
    files_changed++;
    return size % 9 ? (long)size : -1;
}
long vfs_remove(const char *name) { note_text("remove", name); files_changed++; return 0; }
long vfs_rename(const char *from, const char *to) { note_text("rename", from); note_text("to", to); files_changed++; return 0; }
long vfs_mkdir(const char *path) { note_text("directory", path); files_changed++; return 0; }
void vfs_df(uint64_t *left, uint64_t *all) { *all = now % 7 ? 900ull << 20 : 0; *left = (now % 900) << 20; }
int fake_save(const char *name) { note_text("save", name); return now % 4 ? 0 : -1; }

uint8_t *decode_image(const uint8_t *data, int size, int *w, int *h) {
    if (size % 5 == 0) return 0;
    *w = 1 + size % 60;
    *h = 1 + size % 47;
    uint8_t *pixels = malloc(*w * *h * 4);
    for (int i = 0; i < *w * *h * 4; i++) pixels[i] = (uint8_t)(i * 7 + data[0]);
    return pixels;
}
int png_encode(const uint8_t *rgb, int w, int h, uint8_t *out, int room) { abort(); }

uint64_t timer_ms(void) { return now; }
uint64_t timer_ticks(void) { return now / 10; }
uint32_t timer_hz(void) { return 100; }
void rtc_now(struct rtc_time *t) {
    int s = now / 1000;
    *t = (struct rtc_time){ 2026, 1 + s / 86400 % 12, 1 + s / 3600 % 28, s / 3600 % 24, s / 60 % 60, s % 60 };
}
uint64_t pmm_total_bytes(void) { return 1000ull << 20; }
uint64_t pmm_free_bytes(void) { return (now % 1000) << 20; }
int task_count(void) { return now % 30; }
net_settings_t net_settings(void) { return (net_settings_t){ { 10, 0, 2, now % 256 }, { 10, 0, 2, 2 } }; }
void beep(uint32_t hertz, uint32_t ms) { note("beep", hertz, ms, 0); }
void acpi_poweroff(void) { note("power off", 0, 0, 0); }
void acpi_reboot(void) { note("restart", 0, 0, 0); }
int task_set_nice(int nice) { return 0; }
void console_gfx_release(void) {}
void usb_tablet_poll(void) {}
void usb_kbd_poll(void) {}
void kprintf(const char *format, ...) {}
void *kmalloc(size_t size) { return malloc(size); }
void kfree(void *block) { free(block); }
int vmm_map(uint64_t virt, uint64_t phys, uint64_t flags) { return 0; }
int bochs_vbe_set_mode(int w, int h) { return -1; }

int mouse_x(void) { return pointer_x; }
int mouse_y(void) { return pointer_y; }
int mouse_buttons(void) { return buttons; }
void mouse_read_rel(int *x, int *y) { *x = moved_x; *y = moved_y; moved_x = moved_y = 0; }
int mouse_read_wheel(void) { int was = wheel; wheel = 0; return was; }
void mouse_paint_at(int x, int y) { fb_fill_rect(x, y, 9, 13, 0xABCDEF); }
int mouse_cursor_w(void) { return 12; }
int mouse_cursor_h(void) { return 19; }
int input_trygetchar(void) { return key_count ? keys[--key_count] : -1; }
int input_pop_raw(void) { return raw_count ? raw_keys[--raw_count] : -1; }

static int within(int value, int limit) { return value < 0 ? 0 : value >= limit ? limit - 1 : value; }

static void point_at(int x, int y) {
    x = within(x, WIDTH);
    y = within(y, HEIGHT);
    moved_x += x - pointer_x;
    moved_y += y - pointer_y;
    pointer_x = x;
    pointer_y = y;
}

static void move_pointer(void) {
    uint32_t place = rng_below(8), a = (uint32_t)rng_next(), b = (uint32_t)rng_next();
    if (ctx_open && place < 5) return point_at(ctx_x + a % 170, ctx_y + b % 120);
    if (place == 0 && buttons & 1 && a % 4) {
        return a % 4 == 1 ? point_at(b % WIDTH, 5) : point_at(a % 4 == 2 ? 5 : WIDTH - 5, 100 + b % 300);
    }
    if (place == 0) return point_at(a % WIDTH, b % HEIGHT);
    if (place == 1) return point_at(a % WIDTH, HEIGHT - 1 - b % 34);
    if (place == 2 || !win_count) return point_at(pointer_x + a % 30 - 15, pointer_y + b % 30 - 15);
    for (int i = 0; i < 3 && windows[a % win_count].kind != KIND_FILES; i++) a = (uint32_t)rng_next();
    window_t *w = &windows[a % win_count];
    a >>= 8;
    switch (place) {
    case 3: return point_at(w->x + a % w->w, w->y + b % 26);
    case 4: return point_at(w->x + w->w - 21 + a % 14, w->y + 6 + b % 14);
    case 5: return point_at(w->x + w->w - 16 + a % 16, w->y + w->h - 16 + b % 16);
    case 6: return point_at(w->x + a % w->w, w->y + 26 + b % (w->h - 26));
    default: return point_at(w->x + 7 + (w->w - 14) / 8 * 8 + a % 3, w->y + 32 + b % 200);
    }
}

static void press_keys_for_files(void) {
    static const char *orders[] = {
        "dd", "dy", "dn", "nab\n", "nab\b\n", "nQ\x1b", "r5\n", "r\b\b.C\n", "c\x12v", "x\bv", "x\x12\nv", "w", "\x12w", "o", "\n",
        "\x12\n", "\x12\x12\n", "\x11\n", "\b", "\x12\x12\x12w", "\x12\x12\x12\x12\x12w",
        "\x12\x12\x12\x12" "c\x11\x11\x11\x11\nv", "\x12\x12\x12\x12x\x11\x11\x11\x11\nv",
    };
    const char *order = orders[rng_below(sizeof orders / sizeof orders[0])];
    int length = strlen(order);
    for (int i = 0; i < length; i++) keys[i] = order[length - 1 - i];
    key_count = length;
}

static void press_keys(void) {
    static const uint8_t special[] = {
        0x1D, 0x0E, 0x18, 0x0F, 0x10, 0x17, 0x1E, 0x1A, 0x19, 0x1C, 0x11, 0x12, 0x13, 0x14, 0x11, 0x12, '\n', '\n', 27,
        27, 8, '\t', 0x7F, 0x9B,
    };
    key_count = 1 + rng_below(3);
    for (int i = 0; i < key_count; i++) {
        uint32_t kind = rng_below(8), which = (uint32_t)rng_next();
        keys[i] = kind == 0 ? which % 256 : kind == 1 ? 32 + which % 95 : special[which % sizeof special];
    }
}

static void open_from_end_of_menu(void) {
    int up = 3 + rng_below(4);
    keys[0] = '\n';
    for (int i = 1; i <= up; i++) keys[i] = 0x11;
    keys[up + 1] = 0x13;
    keys[up + 2] = 0x14;
    keys[up + 3] = 0x19;
    key_count = up + 4;
}

static void press_raw_keys(void) {
    static const uint8_t codes[] = {
        0x38, 0x38, 0x5B, 0x5B, 0x1D, 0x2A, 0x36, 0x0F, 0x3E, 0x4B, 0x4D, 0x48, 0x50, 0x02, 0x03, 0x04, 0x05, 0x06, 0x1E,
    };
    raw_count = 1 + rng_below(4);
    for (int i = 0; i < raw_count; i++) {
        uint32_t which = rng_below(sizeof codes);
        raw_keys[i] = codes[which] | (rng_below(4) != 0) << 8;
    }
}

static void press_chord(void) {
    static const uint8_t chords[][3] = {
        { 0x4B, 0x38, 0x1D }, { 0x4D, 0x38, 0x1D }, { 0x0F, 0x0F, 0x38 }, { 0x0F, 0x38, 0x2A }, { 0x3E, 0x38, 0x38 },
        { 0x03, 0x5B, 0x5B }, { 0x02, 0x5B, 0x5B }, { 0x04, 0x5B, 0x2A },
    };
    const uint8_t *chord = chords[rng_below(sizeof chords / sizeof chords[0])];
    raw_count = 3;
    for (int i = 0; i < 3; i++) raw_keys[i] = chord[i];
}

static void change_programs(void) {
    struct app *a = &programs[rng_below(PROGRAMS)];
    uint32_t change = rng_below(6);
    if (change < 2) return start_program();
    if (!a->is_used) return;
    if (change == 2) a->is_alive = 0;
    if (change == 3) a->is_dirty = 1;
    if (change == 4) { a->width = a->width ? 0 : 60 + rng_below(300); a->height = 50; }
    if (change == 5) snprintf(page, sizeof page, "http://192.0.2.%u/", (unsigned)(now % 256));
}

static void change_clients(void) {
    struct client *c = &clients[rng_below(CLIENTS)];
    uint32_t change = rng_below(8);
    if (change < 5) { is_painted = 1; return; }
    if (change == 5) { c->is_ready = !c->is_ready; return; }
    if (change == 6) { c->is_used = !c->is_used; return; }
    c->width = 20 + rng_below(400);
    c->height = 20 + rng_below(380);
    c->pid = 98 + rng_below(12);
    c->x = (int)rng_below(100) - 30;
    c->y = (int)rng_below(100) - 30;
    c->format = rng_below(2);
}

static void act(void) {
    now += rng_below(8) ? rng_below(60) : rng_below(1500);
    files_changed += rng_below(50) == 0;
    if (clicks_left) { clicks_left--; buttons ^= 1; return; }
    uint32_t kind = rng_below(24);
    if (kind < 7) move_pointer();
    else if (kind < 11) { move_pointer(); buttons ^= 1; }
    else if (kind == 11) clicks_left = 4;
    else if (kind < 14) { if (!(buttons & 2)) move_pointer(); buttons ^= 2; }
    else if (kind == 14) buttons ^= 4;
    else if (kind == 15) wheel = (int)rng_below(21) - 10;
    else if (kind == 16 && rng_below(3) == 0) open_from_end_of_menu();
    else if (kind < 18 && win_count && windows[win_count - 1].kind == KIND_FILES) press_keys_for_files();
    else if (kind < 19) press_keys();
    else if (kind == 19) press_raw_keys();
    else if (kind == 20) press_chord();
    else if (kind == 21) change_programs();
    else change_clients();
}

void idle_hlt(void) {
    static int step;
    for (int i = 0; i < WIDTH * HEIGHT; i++) fold_state = (fold_state ^ display[i]) * 0x100000001B3ull;
    step++;
    if (step % 5 == 0) record_fold("steps");
    if (step == STEPS) {
        fflush(stdout);
        exit(0);
    }
    act();
}

int main(void) {
    static unsigned out[200 * 150];
    rng_seed(0xDE5C);
    for (int i = 0; i < PICTURE * PICTURE; i++) picture[i] = (uint32_t)rng_next();
    fb_repoint((uint64_t)(uintptr_t)display, WIDTH, HEIGHT);
    for (int session = 0; session < SESSIONS; session++) {
        int status = 0;
        pid_t child = fork();
        rng_seed(session);
        if (child == 0) desktop_run();
        waitpid(child, &status, 0);
        if (status) return 1;
    }
    for (int key = 0; key < 256; key++) {
        int needs_shift = 0;
        fold_number(desktop_key_to_evdev_shift(key, &needs_shift));
        fold_number(needs_shift);
    }
    record_fold("keys");
    for (int i = 0; i < 40; i++) {
        char name[8];
        snprintf(name, sizeof name, "%d", i);
        int w = 1 + rng_below(200);
        int h = 1 + rng_below(150), size[2] = { 0, 0 };
        memset(out, 0, sizeof out);
        int result = desktop_load_image(name, out, w, h, size);
        note("picture", result, size[0], size[1]);
        fold(out, w * h * 4);
    }
    record_fold("pictures");
    return 0;
}
