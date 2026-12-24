#include "ulib.h"
#include "image.h"

#define W 480
#define H 384
#define IMGH 360

static unsigned *FB;
static unsigned char FONT[128 * 16];

static void putpx(int x, int y, unsigned c) { if (x >= 0 && x < W && y >= 0 && y < H) FB[y * W + x] = c; }
static void fill(int x0, int y0, int w, int h, unsigned c) { for (int y = y0; y < y0 + h; y++) for (int x = x0; x < x0 + w; x++) putpx(x, y, c); }
static void ch(char c, int px, int py, unsigned col) { unsigned u = (unsigned char)c; if (u >= 128) u = '?';
    const unsigned char *g = &FONT[u * 16]; for (int r = 0; r < 16; r++) for (int b = 0; b < 8; b++) if ((g[r] >> (7 - b)) & 1) putpx(px + b, py + r, col); }
static void text(const char *s, int x, int y, unsigned col) { for (int i = 0; s[i]; i++) { ch(s[i], x, y, col); x += 8; } }

static int ci(char a) { return (a >= 'A' && a <= 'Z') ? a + 32 : a; }
static int slen(const char *s) { int n = 0; while (s[n]) n++; return n; }
static int ext_is(const char *n, const char *e) {
    int ln = slen(n), le = slen(e);
    if (ln < le + 1 || n[ln - le - 1] != '.') return 0;
    for (int i = 0; i < le; i++) if (ci(n[ln - le + i]) != ci(e[i])) return 0;
    return 1;
}
static int is_img(const char *n) { return ext_is(n,"png")||ext_is(n,"gif")||ext_is(n,"jpg")||ext_is(n,"jpeg")||ext_is(n,"bmp")||ext_is(n,"svg")||ext_is(n,"webp")||ext_is(n,"web"); }
static int eq_ci(const char *a, const char *b) { int i = 0; while (a[i] && b[i]) { if (ci(a[i]) != ci(b[i])) return 0; i++; } return a[i] == b[i]; }
static void putint(char *b, int *p, int v) { if (v < 0) { b[(*p)++] = '-'; v = -v; }
    char t[10]; int i = 0; if (v == 0) t[i++] = '0'; while (v) { t[i++] = '0' + v % 10; v /= 10; } while (i) b[(*p)++] = t[--i]; }

static unsigned char g_file[512 * 1024], *g_dec;

static int decode_native(const char *name, int *nw, int *nh) {
    long n = sys_readfile(name, g_file, sizeof g_file);
    if (n <= 0) return -1;
    int w = 0, h = 0;
    free(g_dec);
    g_dec = g_file[0] == '<' ? decode_svg(g_file, (int)n, &w, &h) : decode_image(g_file, (int)n, &w, &h);
    if (!g_dec) return -1;
    *nw = w; *nh = h; return 0;
}

static int zoom = 1, panx = 0, pany = 0;

static void blit_scaled(int nw, int nh) {
    for (int i = 0; i < IMGH * W; i++) FB[i] = 0x14181E;
    int dw = W, dh = (int)((long)nh * W / nw);
    if (dh > IMGH) { dh = IMGH; dw = (int)((long)nw * IMGH / nh); }
    if (dw < 1) dw = 1;
    if (dh < 1) dh = 1;
    int ox = (W - dw) / 2, oy = (IMGH - dh) / 2;
    int vw = nw / zoom, vh = nh / zoom;
    if (vw < 1) vw = 1;
    if (vh < 1) vh = 1;
    if (panx > nw - vw) panx = nw - vw;
    if (pany > nh - vh) pany = nh - vh;
    if (panx < 0) panx = 0;
    if (pany < 0) pany = 0;
    for (int y = 0; y < dh; y++) {
        int sy = pany + (int)((long)y * vh / dh); if (sy >= nh) sy = nh - 1;
        for (int x = 0; x < dw; x++) {
            int sx = panx + (int)((long)x * vw / dw); if (sx >= nw) sx = nw - 1;
            unsigned char *p = &g_dec[((long)sy * nw + sx) * 4];
            FB[(oy + y) * W + (ox + x)] = ((unsigned)p[0] << 16) | ((unsigned)p[1] << 8) | p[2];
        }
    }
}

static int save_view(int nw, int nh) {
    if (nw <= 0 || nh <= 0) return -1;
    long np = (long)nw * nh;
    unsigned *out = malloc((unsigned long)np * 4);
    if (!out) return -1;
    for (long i = 0; i < np; i++) {
        unsigned char *p = &g_dec[i * 4];
        out[i] = ((unsigned)p[0] << 16) | ((unsigned)p[1] << 8) | p[2];
    }
    long rc = sys_savebmp("VIEW.BMP", out, nw, nh);
    free(out);
    return (int)rc;
}

static char names[64][24];
static int nimg;

int main(void) {
    if (sys_gfx_init(W, H) < 0) { print("imgview: gfx init failed\n"); return 1; }
    FB = (unsigned *)malloc((unsigned long)W * H * 4);
    if (!FB || sys_font(FONT, sizeof FONT) < 0) { print("imgview: init failed\n"); return 1; }

    char *lst = (char *)malloc(16384);
    if (lst) { if (sys_list(lst, 16384) < 0) lst[0] = 0; }
    for (int i = 0; lst && lst[i] && nimg < 64; ) {
        char nm[24]; int p = 0;
        while (lst[i] && lst[i] != ' ' && lst[i] != '\n' && p < 23) nm[p++] = lst[i++];
        nm[p] = 0;
        while (lst[i] && lst[i] != '\n') i++;
        if (lst[i] == '\n') i++;
        if (p > 0 && is_img(nm)) { for (int k = 0; k <= p && k < 24; k++) names[nimg][k] = nm[k]; nimg++; }
    }

    int idx = 0, prev = -1, outwh[2] = { 0, 0 }, decoded = 0, dirty = 1;
    char arg[24];
    if (sys_getarg(arg, sizeof arg) > 0)
        for (int i = 0; i < nimg; i++) if (eq_ci(names[i], arg)) { idx = i; break; }
    int prevb = 0;
    for (;;) {
        if (idx != prev) {
            prev = idx; zoom = 1; panx = pany = 0;
            if (nimg == 0) decoded = 0;
            else {
                int nw = 0, nh = 0;
                if (decode_native(names[idx], &nw, &nh) == 0) { outwh[0] = nw; outwh[1] = nh; decoded = 1; }
                else { outwh[0] = outwh[1] = 0; decoded = -1; }
            }
            dirty = 1;
        }
        if (dirty) {
            if (nimg == 0) {
                for (int i = 0; i < W * H; i++) FB[i] = 0x14181E;
                text("No image files on disk.", 20, 32, 0xE0A0A0);
                text("(expected TEST.PNG, PHOTO.JPG, LOGO.GIF, ...)", 20, 56, 0x808890);
            } else {
                if (decoded == 1) blit_scaled(outwh[0], outwh[1]);
                else { for (int i = 0; i < IMGH * W; i++) FB[i] = 0x281418; text("decode failed", 20, 32, 0xF08080); }
                fill(0, IMGH, W, H - IMGH, 0x101418);
                fill(0, IMGH, W, 1, 0x2A3340);
                char cap[80]; int p = 0;
                for (int k = 0; names[idx][k] && p < 20; k++) cap[p++] = names[idx][k];
                cap[p++] = ' '; cap[p++] = ' ';
                putint(cap, &p, outwh[0]); cap[p++] = 'x'; putint(cap, &p, outwh[1]);
                cap[p++] = ' '; cap[p++] = '['; putint(cap, &p, idx + 1); cap[p++] = '/'; putint(cap, &p, nimg); cap[p++] = ']';
                if (zoom > 1) { cap[p++] = ' '; putint(cap, &p, zoom); cap[p++] = 'x'; }
                cap[p] = 0;
                text(cap, 8, IMGH + 5, 0xC8D0DE);
                text("n/p +/-:zoom s:save q", W - 21 * 8 - 6, IMGH + 5, 0x707888);
            }
            sys_gfx_blit(FB);
            dirty = 0;
        }
        int k = sys_pollkey();
        int psx = outwh[0] / (zoom * 6); if (psx < 1) psx = 1;
        int psy = outwh[1] / (zoom * 6); if (psy < 1) psy = 1;
        if (k == 'q' || k == 27) break;
        else if (nimg > 0 && zoom > 1 && k == 0x11) { pany -= psy; dirty = 1; }
        else if (nimg > 0 && zoom > 1 && k == 0x12) { pany += psy; dirty = 1; }
        else if (nimg > 0 && zoom > 1 && k == 0x13) { panx -= psx; dirty = 1; }
        else if (nimg > 0 && zoom > 1 && k == 0x14) { panx += psx; dirty = 1; }
        else if (nimg > 0 && (k == 'n' || k == ' ' || k == 0x14)) idx = (idx + 1) % nimg;
        else if (nimg > 0 && (k == 'p' || k == 0x13)) idx = (idx + nimg - 1) % nimg;
        else if (nimg > 0 && decoded == 1 && (k == '+' || k == '=') && zoom < 8) {
            panx += (outwh[0] / zoom - outwh[0] / (zoom * 2)) / 2;
            pany += (outwh[1] / zoom - outwh[1] / (zoom * 2)) / 2;
            zoom *= 2; dirty = 1;
        }
        else if (nimg > 0 && (k == '-' || k == '_') && zoom > 1) { zoom /= 2; if (zoom == 1) { panx = pany = 0; } dirty = 1; }
        else if (k == 'w' && nimg > 0) sys_setwall(names[idx]);
        else if (k == 's' && nimg > 0 && outwh[0] > 0) {
            int rc = save_view(outwh[0], outwh[1]);
            fill(0, IMGH, W, H - IMGH, 0x101418); fill(0, IMGH, W, 1, 0x2A3340);
            text(rc >= 0 ? "saved VIEW.BMP (native size)" : "save failed", 8, IMGH + 5, rc >= 0 ? 0x50E0A0 : 0xF08080);
            sys_gfx_blit(FB);
        }
        int mx, my, b = sys_mouse(&mx, &my);
        if ((b & 1) && !(prevb & 1) && mx >= 0 && nimg > 0 && zoom == 1) idx = (mx < W / 2) ? (idx + nimg - 1) % nimg : (idx + 1) % nimg;
        prevb = b;
        sys_sleep(70);
    }
    return 0;
}
