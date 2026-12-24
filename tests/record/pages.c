// with: js png gif jpeg bmp svg webp inflate font fontext http cssprop color url htmlentity htmlattr reader
#define _GNU_SOURCE 1
#include <dirent.h>
#include <signal.h>
#include <stdarg.h>
#include <sys/mman.h>
#include <sys/prctl.h>
#include <sys/wait.h>
#include <ucontext.h>
#include <unistd.h>

#define BROWSER_RING3 1
#include "browser.c"
#include "rtc.h"
#include "record.h"

#define W 960
#define H 1400
#define LINKS 8
#define BATCHES 40
#define PAGES 25
#define FRAGMENTS 24

static uint32_t canvas[W * H];
static uint64_t ticks = 1000;
static uint64_t *shared;
static char *random_page;

void *kmalloc(size_t n) { return malloc(n); }
void *kzalloc(size_t n) { return calloc(1, n); }
void kfree(void *p) { free(p); }
void kprintf(const char *f, ...) { (void)f; }
int fb_width(void) { return W; }
int fb_height(void) { return H; }
void fb_pixel(int x, int y, uint32_t c) {
    if ((unsigned)x < W && (unsigned)y < H) canvas[y * W + x] = c;
}
void fb_fill_rect(int x, int y, int w, int h, uint32_t c) {
    for (int j = 0; j < h; j++)
        for (int i = 0; i < w; i++) fb_pixel(x + i, y + j, c);
}
void fb_row(int x, int y, int w, const uint32_t *c) {
    for (int i = 0; i < w; i++) fb_pixel(x + i, y, c[i]);
}
static void draw(int x, int y, char ch, uint32_t fg, int has_bg, uint32_t bg, int scale) {
    unsigned char u = (unsigned char)ch >= 128 ? '?' : (unsigned char)ch;
    for (int row = 0; row < 16; row++)
        for (int bit = 0; bit < 8; bit++) {
            int on = font_glyphs[u][row] >> (7 - bit) & 1;
            if (on || has_bg) fb_fill_rect(x + bit * scale, y + row * scale, scale, scale, on ? fg : bg);
        }
}
void fb_glyph(int x, int y, char c, uint32_t fg, uint32_t bg) { draw(x, y, c, fg, 1, bg, 1); }
void fb_glyph_fg(int x, int y, char c, uint32_t fg) { draw(x, y, c, fg, 0, 0, 1); }
void fb_text(int x, int y, const char *s, uint32_t c, int scale) {
    for (int i = 0; s[i]; i++) draw(x + 8 * scale * i, y, s[i], c, 0, 0, scale);
}

long vfs_read(const char *name, void *buf, unsigned long max) {
    char path[512] = "disk/";
    while (*name == '/') name++;
    for (int n = 5; *name && n < 510; name++) path[n++] = *name >= 'a' && *name <= 'z' ? *name - 32 : *name;
    if (random_page && !strcmp(path, "disk/RANDOM")) {
        unsigned long n = strlen(random_page) < max ? strlen(random_page) : max;
        memcpy(buf, random_page, n);
        return (long)n;
    }
    FILE *f = fopen(path, "rb");
    if (!f) return -1;
    long n = (long)fread(buf, 1, max, f);
    fclose(f);
    return n;
}
long vfs_write(const char *name, const void *buf, unsigned long len) { (void)name, (void)buf; return (long)len; }
uint64_t timer_ticks(void) { return ticks; }
void timer_wait(uint64_t t) { (void)t; }
void rtc_now(struct rtc_time *t) { *t = (struct rtc_time){2026, 6, 13, 12, 34, 56}; }
task_t *task_create_stack(void (*entry)(void), uint64_t cr3, void *proc, int size) {
    (void)entry, (void)cr3, (void)proc, (void)size;
    return (task_t *)1;
}

int http_get(const char *host, const char *path, char *out, int max) {
    (void)host;
    int n = snprintf(out, max, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n");
    long body = vfs_read(path, out + n, max - n);
    return body < 0 ? -1 : n + (int)body;
}
int http_get_sse(const char *h, const char *p, char *out, int max) { return http_get(h, p, out, max); }
int http_post(const char *h, const char *p, const char *type, const char *body, int len, char *out, int max) {
    (void)h, (void)p;
    return snprintf(out, max, "HTTP/1.1 200 OK\r\n\r\n%s|%.*s", type ? type : "", len, body);
}
int ws_open(const char *url, int *status) { (void)url; *status = 0; return -1; }
int ws_exchange(int id, const char *sent, int size, char *out, int max, int *n) {
    (void)id, (void)sent, (void)size, (void)out, (void)max, (void)n;
    return -1;
}
int tls_get(const char *h, const char *p, uint8_t *out, int max, uint32_t seed) {
    (void)seed;
    return http_get(h, p, (char *)out, max);
}
int tls_get_sse(const char *h, const char *p, uint8_t *out, int max, uint32_t seed) { return tls_get(h, p, out, max, seed); }
int tls_post(const char *h, const char *p, const char *type, const char *body, int len, uint8_t *out, int max, uint32_t seed) {
    (void)seed;
    return http_post(h, p, type, body, len, (char *)out, max);
}
int tls_cert_status(void) { return 0; }
int tls_chain_anchored(void) { return 1; }
int tls_host_match(void) { return 1; }
const char *tls_leaf_cn(void) { return "demo"; }
const char *tls_leaf_expiry(void) { return "300101000000Z"; }
const char *tls_fail_reason(void) { return "nothing there"; }

static void settle(browser_t *b) {
    for (int i = 0; i < 40; i++) {
        ticks += 3;
        if (g_req) {
            browser_t *wanted = (browser_t *)g_req;
            g_req = 0;
            worker_fetch(wanted);
        }
        browser_poll(b);
    }
}

static void show(browser_t *b) {
    fb_fill_rect(0, 0, W, H, 0xFFFFFF);
    browser_render(b, 0, 0, W, H);
}

static void fixed_time_counter(int signal, siginfo_t *info, void *context) {
    (void)signal, (void)info;
    greg_t *registers = ((ucontext_t *)context)->uc_mcontext.gregs;
    registers[REG_RAX] = 12345;
    registers[REG_RDX] = 0;
    registers[REG_RIP] += sizeof "\x0f\x31" - 1;
}

static int visit(const char *name, const char *keys, int link) {
    fflush(stdout);
    pid_t child = fork();
    if (!child) {
        struct sigaction action = {.sa_sigaction = fixed_time_counter, .sa_flags = SA_SIGINFO};
        sigaction(SIGSEGV, &action, 0);
        prctl(PR_SET_TSC, PR_TSC_SIGSEGV);
        char url[64];
        snprintf(url, sizeof url, "file:/%s", name);
        browser_t *b = browser_create(url);
        settle(b);
        show(b);
        if (link > b->nlink) _exit(1);
        for (int i = 0; i < link; i++) browser_key(b, '\t');
        if (link) browser_key(b, '\n');
        for (; *keys; keys++) {
            browser_key(b, (unsigned char)*keys);
            if (*keys == '\n' || *keys == '\t') { settle(b); show(b); }
        }
        settle(b);
        show(b);
        *shared = 0xCBF29CE484222325ull;
        for (int i = 0; i < W * H; i++) *shared = (*shared ^ (canvas[i] & 0xFFFFFF)) * 0x100000001B3ull;
        _exit(0);
    }
    int status;
    waitpid(child, &status, 0);
    if (WIFSIGNALED(status)) *shared = 0;
    if (!WIFEXITED(status) || !WEXITSTATUS(status)) fold_number((int64_t)*shared);
    return status == 0;
}

static char *find(char *text, char wanted) {
    while (*text && *text != wanted) text++;
    return text;
}

static char *lines[256];
static int read_lines(const char *path) {
    static char text[1 << 16];
    FILE *f = fopen(path, "r");
    text[fread(text, 1, sizeof text - 1, f)] = 0;
    fclose(f);
    int n = 0;
    for (char *at = text; *at; at = find(at, 0) + 1) {
        lines[n++] = at;
        *find(at, '\n') = 0;
    }
    return n;
}

static void unescape(char *text) {
    char *to = text;
    while (*text) {
        if (text[0] != '\\') { *to++ = *text++; continue; }
        char hex[3] = {text[2], text[1] == 'x' ? text[3] : 0, 0};
        if (text[1] == 'x') { *to++ = (char)strtol(hex, 0, 16); text += 4; continue; }
        *to++ = text[1] == 'n' ? '\n' : text[1] == 't' ? '\t' : text[1];
        text += 2;
    }
    *to = 0;
}

int main(void) {
    shared = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
    struct dirent **names;
    int count = scandir("disk", &names, 0, alphasort);
    for (int i = 0; i < count; i++) {
        const char *name = names[i]->d_name;
        if (strlen(name) < 4 || strcmp(name + strlen(name) - 4, ".HTM")) continue;
        for (int link = 0; link <= LINKS && visit(name, "", link); link++) { }
        record_fold(name);
    }
    count = read_lines("tests/recorded/pages/keys.txt");
    for (int i = 0; i < count; i++) {
        char name[128];
        snprintf(name, sizeof name, "%s", lines[i]);
        char *keys = find(name, ' ');
        *keys++ = 0;
        unescape(keys);
        visit(name, keys, 0);
        record_fold(lines[i]);
    }
    count = read_lines("tests/recorded/pages/fragments.txt");
    rng_seed(27);
    random_page = malloc(1 << 16);
    for (int batch = 0; batch < BATCHES; batch++) {
        for (int page = 0; page < PAGES; page++) {
            char *at = random_page + sprintf(random_page, "<html>\n");
            for (int i = rng_below(FRAGMENTS) + 1; i > 0; i--) at += sprintf(at, "%s\n", lines[rng_below(count)]);
            visit("RANDOM", "", 0);
        }
        char name[32];
        sprintf(name, "random %d", batch);
        record_fold(name);
    }
    fflush(stdout);
    _exit(0);
}
