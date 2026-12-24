#include "ulib.h"
#include "browser.h"
#include "net.h"
#include "rtc.h"
#include <stddef.h>
#include <stdint.h>

#define W 960
#define H 720
static uint32_t *CANVAS;
static unsigned char FONT[128 * 16];

size_t strlen(const char *s) { const char *p = s; while (*p) p++; return (size_t)(p - s); }
int strcmp(const char *a, const char *b) { while (*a && *a == *b) { a++; b++; } return (int)(unsigned char)*a - (int)(unsigned char)*b; }
int memcmp(const void *a, const void *b, size_t n) { const unsigned char *x = a, *y = b; for (size_t i = 0; i < n; i++) if (x[i] != y[i]) return (int)x[i] - (int)y[i]; return 0; }

void *kmalloc(size_t n) { return malloc(n); }
void *kzalloc(size_t n) { void *p = malloc(n); if (p) memset(p, 0, n); return p; }
void  kfree(void *p) { free(p); }

void kprintf(const char *f, ...) { (void)f; }

int fb_width(void) { return W; }
int fb_height(void) { return H; }
void fb_pixel(int x, int y, uint32_t c) { if ((unsigned)x < (unsigned)W && (unsigned)y < (unsigned)H) CANVAS[y * W + x] = c; }
void fb_fill_rect(int x, int y, int w, int h, uint32_t c) {
    if (x < 0) { w += x; x = 0; } if (y < 0) { h += y; y = 0; }
    if (x + w > W) w = W - x; if (y + h > H) h = H - y;
    for (int j = 0; j < h; j++) for (int i = 0; i < w; i++) CANVAS[(y + j) * W + (x + i)] = c;
}
void fb_row(int x, int y, int w, const uint32_t *colors) {
    if (y < 0 || y >= H) return;
    int lo = x < 0 ? -x : 0, hi = w;
    if (x + hi > W) hi = W - x;
    for (int i = lo; i < hi; i++) CANVAS[y * W + x + i] = colors[i];
}
static void g_draw(int x, int y, char ch, uint32_t fg, int hasbg, uint32_t bg, int sc) {
    unsigned u = (unsigned char)ch; if (u >= 128) u = '?';
    const unsigned char *g = &FONT[u * 16];
    for (int r = 0; r < 16; r++) for (int b = 0; b < 8; b++) {
        int on = (g[r] >> (7 - b)) & 1;
        if (on || hasbg) {
            uint32_t col = on ? fg : bg;
            for (int yy = 0; yy < sc; yy++) for (int xx = 0; xx < sc; xx++) fb_pixel(x + b * sc + xx, y + r * sc + yy, col);
        }
    }
}
void fb_glyph(int x, int y, char c, uint32_t fg, uint32_t bg) { g_draw(x, y, c, fg, 1, bg, 1); }
void fb_glyph_fg(int x, int y, char c, uint32_t fg) { g_draw(x, y, c, fg, 0, 0, 1); }
void fb_text(int x, int y, const char *s, uint32_t c, int sc) { if (sc < 1) sc = 1; for (int i = 0; s[i]; i++) { g_draw(x, y, s[i], c, 0, 0, sc); x += 8 * sc; } }

int http_get(const char *host, const char *path, char *out, int max) { return (int)sys_http(host, path, out, (unsigned long)max); }
int http_get_sse(const char *host, const char *path, char *out, int max) { return (int)sys_http(host, path, out, (unsigned long)max); }
int http_post(const char *h, const char *p, const char *ct, const char *b, int bl, char *o, int max) { (void)h; (void)p; (void)ct; (void)b; (void)bl; (void)o; (void)max; return -1; }
int ws_open(const char *url, int *status) { return (int)sys_ws_open(url, status); }
int ws_exchange(int id, const char *sendbuf, int sendtot, char *out, int outmax, int *nrecv) { return (int)sys_ws_exchange(id, sendbuf, sendtot, out, outmax, nrecv); }

static int g_sock = -1;
int tcp_connect(tcp_conn *c, const uint8_t ip[4], uint16_t port) {
    (void)c; g_sock = sys_socket(2, 1); if (g_sock < 0) return -1;
    return sys_connect(g_sock, ip, (int)port);
}
int tcp_write(tcp_conn *c, const uint8_t *data, int len) { (void)c; return (int)sys_fdwrite(g_sock, data, (unsigned long)len); }
int tcp_read(tcp_conn *c, uint8_t *out, int max, uint64_t ticks) { (void)c; (void)ticks; return (int)sys_fdread(g_sock, out, (unsigned long)max); }
void tcp_close(tcp_conn *c) { (void)c; if (g_sock >= 0) { sys_fdclose(g_sock); g_sock = -1; } }
int parse_ipv4(const char *s, uint8_t out[4]) {
    int oct = 0, v = 0, any = 0;
    for (int i = 0; i < 4; i++) out[i] = 0;
    for (const char *p = s; ; p++) {
        if (*p >= '0' && *p <= '9') { v = v * 10 + (*p - '0'); any = 1; if (v > 255) return -1; }
        else if (*p == '.' || *p == 0) {
            if (!any || oct > 3) return -1;
            out[oct++] = (uint8_t)v; v = 0; any = 0;
            if (*p == 0) break;
        } else return -1;
    }
    return oct == 4 ? 0 : -1;
}
int dns_resolve(const char *host, uint8_t out_ip[4]) {
    char b[80];
    long r = sys_resolve(host, b, sizeof b);
    if (r < 0) return -1;
    b[sizeof b - 1] = 0;
    int oi = 0, v = 0, have = 0;
    for (int i = 0; i < (int)sizeof b && b[i] && oi < 4; i++) {
        char ch = b[i];
        if (ch >= '0' && ch <= '9') { v = v * 10 + (ch - '0'); have = 1; }
        else if (have) { out_ip[oi++] = (uint8_t)v; v = 0; have = 0; }
    }
    if (have && oi < 4) out_ip[oi++] = (uint8_t)v;
    return oi == 4 ? 0 : -1;
}
int smp_current_cpu(void) { return 0; }

long vfs_read(const char *name, void *buf, unsigned long max) { return sys_readfile(name, buf, max); }
long vfs_write(const char *name, const void *buf, unsigned long len) { return sys_writefile(name, buf, len); }

uint64_t timer_ticks(void) { return sys_uptime_ms() / 10; }
void timer_wait(int t) { sys_sleep(t * 10); }

void rtc_now(struct rtc_time *t) {
    t->year = 2026; t->month = 1; t->day = 1; t->hour = 0; t->min = 0; t->sec = 0;
    char b[48]; long n = sys_time(b, sizeof b); if (n <= 0) return;
    int *f[6] = { &t->year, &t->month, &t->day, &t->hour, &t->min, &t->sec };
    int fi = 0, v = 0, have = 0;
    for (long i = 0; i < n && fi < 6; i++) { char c = b[i];
        if (c >= '0' && c <= '9') { v = v * 10 + (c - '0'); have = 1; }
        else if (have) { *f[fi++] = v; v = 0; have = 0; } }
    if (have && fi < 6) *f[fi++] = v;
}

typedef struct task task_t;
task_t *task_create_stack(void (*entry)(void), uint64_t cr3, void *proc, int sz) {
    (void)cr3; (void)proc;
    if (sz <= 0) sz = 256 * 1024;
    char *stk = (char *)malloc((unsigned long)sz);
    if (stk) sys_clone((void *)entry, stk + sz, 0);
    return (task_t *)1;
}

int main(void) {
    if (sys_gfx_init(W, H) < 0) { print("webview: gfx init failed\n"); return 1; }
    CANVAS = (uint32_t *)malloc((unsigned long)W * H * 4);
    if (!CANVAS || sys_font(FONT, sizeof FONT) < 0) { print("webview: init failed\n"); return 1; }

    static char address[1024];
    browser_t *b = browser_create(sys_getarg(address, sizeof address) > 0 ? address : 0);
    if (!b) { print("webview: create failed\n"); return 1; }

    sys_pledge("stdio rpath wpath inet gfx thread");

    int pb = 0;
    for (;;) {
        browser_poll(b);
        browser_render(b, 0, 0, W, H);
        sys_gfx_blit(CANVAS);
        int k = sys_pollkey();
        if (k) browser_key(b, k);
        int mx, my, btn = sys_mouse(&mx, &my);
        if ((btn & 1) && !(pb & 1) && mx >= 0) browser_click(b, mx, my, W, H);
        pb = btn;
        sys_sleep(25);
    }
    return 0;
}
