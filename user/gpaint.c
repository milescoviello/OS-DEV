#include "ulib.h"
#include "image.h"

#define W  640
#define H  420
#define TB 22
#define NC 12
#define SW 20

static unsigned      *FB;
static unsigned char  FONT[128 * 16];
static int  cur = 0;
static int  brush = 3;
static char msg[40];
enum { T_FREE, T_LINE, T_RECT, T_BOX, T_OVAL, T_FILL, T_N };
static int  tool = T_FREE;
static const char *TOOLNAME[T_N] = { "pen", "line", "rect", "box", "oval", "fill" };
static unsigned *BK;

#define ART_H   (H - TB)
#define PNG_ROWS ((1 + W * 3) * ART_H)
#define PNG_OUT (PNG_ROWS + PNG_ROWS / 2 + 1024)
static unsigned char png_rgb[W * ART_H * 3], png_out[PNG_OUT];

static const unsigned PAL[NC] = {
    0x000000, 0xFFFFFF, 0x808080, 0xE03030, 0xF08000, 0xF0D000,
    0x30B030, 0x30C0C0, 0x3060E0, 0x8030C0, 0xE040A0, 0x8B5A2B
};

static void scpy(char *d, const char *s) { int i = 0; for (; s[i]; i++) d[i] = s[i]; d[i] = 0; }

static void rect(int x, int y, int w, int h, unsigned c) {
    for (int yy = y; yy < y + h; yy++) for (int xx = x; xx < x + w; xx++)
        if (xx >= 0 && xx < W && yy >= 0 && yy < H) FB[yy * W + xx] = c;
}
static void ch(char c, int px, int py, unsigned col) {
    unsigned u = (unsigned char)c; if (u >= 128) u = '?';
    const unsigned char *g = &FONT[u * 16];
    for (int r = 0; r < 16; r++) for (int b = 0; b < 8; b++)
        if ((g[r] >> (7 - b)) & 1) { int X = px + b, Y = py + r; if (X >= 0 && X < W && Y >= 0 && Y < H) FB[Y * W + X] = col; }
}
static void text(const char *t, int x, int y, unsigned col) { for (int i = 0; t[i]; i++) { ch(t[i], x, y, col); x += 8; } }

static void putpx(int x, int y, unsigned c) { if (x >= 0 && x < W && y >= TB && y < H) FB[y * W + x] = c; }
static void disc(int cx, int cy, int r, unsigned c) {
    for (int y = -r; y <= r; y++) for (int x = -r; x <= r; x++) if (x * x + y * y <= r * r) putpx(cx + x, cy + y, c);
}
static void seg(int x0, int y0, int x1, int y1, int r, unsigned c) {
    int dx = x1 - x0, dy = y1 - y0;
    int ax = dx < 0 ? -dx : dx, ay = dy < 0 ? -dy : dy, n = ax > ay ? ax : ay; if (n < 1) n = 1;
    for (int i = 0; i <= n; i++) disc(x0 + dx * i / n, y0 + dy * i / n, r, c);
}
static void cfill(int x0, int y0, int x1, int y1, unsigned c) {
    if (x0 > x1) { int t = x0; x0 = x1; x1 = t; }
    if (y0 > y1) { int t = y0; y0 = y1; y1 = t; }
    for (int y = y0; y <= y1; y++) for (int x = x0; x <= x1; x++) putpx(x, y, c);
}
static void oval(int x0, int y0, int x1, int y1, int r, unsigned c) {
    if (x0 > x1) { int t = x0; x0 = x1; x1 = t; }
    if (y0 > y1) { int t = y0; y0 = y1; y1 = t; }
    long a = (x1 - x0) / 2, b = (y1 - y0) / 2, cx = x0 + a, cy = y0 + b;
    if (a <= 0 || b <= 0) {
        if (a <= 0) seg(cx, y0, cx, y1, r, c);
        else        seg(x0, cy, x1, cy, r, c);
        return;
    }
    long a2 = a * a, b2 = b * b, x = 0, y = b, dx = 0, dy = 2 * a2 * y;
    long d = b2 - a2 * b + a2 / 4;
    while (dx < dy) {
        disc(cx + x, cy + y, r, c); disc(cx - x, cy + y, r, c); disc(cx + x, cy - y, r, c); disc(cx - x, cy - y, r, c);
        if (d < 0) { x++; dx += 2 * b2; d += dx + b2; }
        else { x++; y--; dx += 2 * b2; dy -= 2 * a2; d += dx - dy + b2; }
    }
    d = b2 * (2 * x + 1) * (2 * x + 1) / 4 + a2 * (y - 1) * (y - 1) - a2 * b2;
    while (y >= 0) {
        disc(cx + x, cy + y, r, c); disc(cx - x, cy + y, r, c); disc(cx + x, cy - y, r, c); disc(cx - x, cy - y, r, c);
        if (d > 0) { y--; dy -= 2 * a2; d += a2 - dy; }
        else { y--; x++; dx += 2 * b2; dy -= 2 * a2; d += dx - dy + a2; }
    }
}
static void flood(int sx, int sy, unsigned newc) {
    if (sx < 0 || sx >= W || sy < TB || sy >= H) return;
    unsigned oldc = FB[sy * W + sx];
    if (oldc == newc) return;
    long cap = (long)W * (H - TB);
    int *stk = (int *)malloc((unsigned long)cap * 2 * sizeof(int));
    if (!stk) return;
    long sp = 0; stk[sp++] = sx; stk[sp++] = sy;
    while (sp > 0) {
        int y = stk[--sp], x = stk[--sp];
        if (FB[y * W + x] != oldc) continue;
        int xl = x; while (xl > 0 && FB[y * W + xl - 1] == oldc) xl--;
        int xr = x; while (xr < W - 1 && FB[y * W + xr + 1] == oldc) xr++;
        for (int xx = xl; xx <= xr; xx++) FB[y * W + xx] = newc;
        for (int ny = y - 1; ny <= y + 1; ny += 2) {
            if (ny < TB || ny >= H) continue;
            int xx = xl;
            while (xx <= xr) {
                while (xx <= xr && FB[ny * W + xx] != oldc) xx++;
                if (xx > xr) break;
                int start = xx;
                while (xx <= xr && FB[ny * W + xx] == oldc) xx++;
                if (sp < cap * 2 - 2) { stk[sp++] = xx - 1; stk[sp++] = ny; }
                (void)start;
            }
        }
    }
    free(stk);
}
static void canvas_copy(unsigned *dst, const unsigned *src) { long n = (long)W * (H - TB); for (long i = 0; i < n; i++) dst[i] = src[i]; }

#define UNDO_N 8
static unsigned undo_ring[UNDO_N][W * ART_H];
static unsigned redo_ring[UNDO_N][W * ART_H];
static int undo_count, undo_head, redo_count, redo_head;

static void undo_push(void) {
    canvas_copy(undo_ring[undo_head], &FB[TB * W]);
    undo_head = (undo_head + 1) % UNDO_N;
    if (undo_count < UNDO_N) undo_count++;
    redo_count = 0; redo_head = 0;
}
static int undo_pop(void) {
    if (undo_count == 0) return 0;
    canvas_copy(redo_ring[redo_head], &FB[TB * W]);
    redo_head = (redo_head + 1) % UNDO_N;
    if (redo_count < UNDO_N) redo_count++;
    undo_head = (undo_head - 1 + UNDO_N) % UNDO_N;
    undo_count--;
    canvas_copy(&FB[TB * W], undo_ring[undo_head]);
    return 1;
}
static int redo_pop(void) {
    if (redo_count == 0) return 0;
    canvas_copy(undo_ring[undo_head], &FB[TB * W]);
    undo_head = (undo_head + 1) % UNDO_N;
    if (undo_count < UNDO_N) undo_count++;
    redo_head = (redo_head - 1 + UNDO_N) % UNDO_N;
    redo_count--;
    canvas_copy(&FB[TB * W], redo_ring[redo_head]);
    return 1;
}

static void save_png(void) {
    for (int y = 0; y < ART_H; y++) {
        unsigned char *r = png_rgb + (long)y * W * 3;
        for (int x = 0; x < W; x++) {
            unsigned c = FB[(TB + y) * W + x];
            r[x * 3 + 0] = (c >> 16) & 0xff; r[x * 3 + 1] = (c >> 8) & 0xff; r[x * 3 + 2] = c & 0xff;
        }
    }
    int n = png_encode(png_rgb, W, ART_H, png_out, PNG_OUT);
    if (n > 0 && sys_writefile("PAINT.PNG", png_out, (unsigned long)n) >= 0) scpy(msg, "saved PAINT.PNG");
    else scpy(msg, "PNG save failed");
}

static void draw_toolbar(void) {
    rect(0, 0, W, TB, 0x1A1A24);
    for (int i = 0; i < NC; i++) {
        int x = 3 + i * SW;
        rect(x, 3, SW - 3, TB - 6, PAL[i]);
        if (i == cur) {
            rect(x - 1, 1, SW - 1, 1, 0xFFFFFF); rect(x - 1, TB - 2, SW - 1, 1, 0xFFFFFF);
            rect(x - 1, 1, 1, TB - 2, 0xFFFFFF); rect(x + SW - 3, 1, 1, TB - 2, 0xFFFFFF);
        }
    }
    int tx = 3 + NC * SW + 8;
    if (msg[0]) { text(msg, tx, 3, 0x46E05A); return; }
    char s[80]; int p = 0;
    const char *tn = TOOLNAME[tool]; for (int i = 0; tn[i]; i++) s[p++] = tn[i];
    const char *pre = "  br "; for (int i = 0; pre[i]; i++) s[p++] = pre[i];
    if (brush >= 10) s[p++] = (char)('0' + brush / 10);
    s[p++] = (char)('0' + brush % 10);
    const char *post = "  [ ]size  f l r b o g  u undo y redo  s bmp p png  Esc";
    for (int i = 0; post[i]; i++) s[p++] = post[i];
    s[p] = 0;
    text(s, tx, 3, 0xC8D0F0);
}

int main(void) {
    if (sys_gfx_init(W, H) < 0) { print("gpaint: gfx init failed\n"); return 1; }
    FB = (unsigned *)malloc((unsigned long)W * H * 4);
    BK = (unsigned *)malloc((unsigned long)W * H * 4);
    if (!FB || !BK || sys_font(FONT, sizeof FONT) < 0) { print("gpaint: init failed\n"); return 1; }
    rect(0, TB, W, H - TB, 0xFFFFFF);
    draw_toolbar();
    sys_gfx_blit(FB);

    int wasdown = 0, sx = 0, sy = 0, lx = 0, ly = 0;
    for (;;) {
        int dirty = 0;
        int k = sys_pollkey();
        if (k >= 0 && k != 's' && msg[0]) { msg[0] = 0; draw_toolbar(); dirty = 1; }
        if (k == 27) break;
        else if (k == 'c') { undo_push(); rect(0, TB, W, H - TB, 0xFFFFFF); draw_toolbar(); dirty = 1; }
        else if (k == 'u') { if (undo_pop()) { draw_toolbar(); dirty = 1; } }
        else if (k == 'y') { if (redo_pop()) { draw_toolbar(); dirty = 1; } }
        else if (k == 'e') { cur = 1; draw_toolbar(); dirty = 1; }
        else if (k == '[') { if (brush > 1) brush--; draw_toolbar(); dirty = 1; }
        else if (k == ']') { if (brush < 24) brush++; draw_toolbar(); dirty = 1; }
        else if (k == 'f') { tool = T_FREE; draw_toolbar(); dirty = 1; }
        else if (k == 'l') { tool = T_LINE; draw_toolbar(); dirty = 1; }
        else if (k == 'r') { tool = T_RECT; draw_toolbar(); dirty = 1; }
        else if (k == 'b') { tool = T_BOX;  draw_toolbar(); dirty = 1; }
        else if (k == 'o') { tool = T_OVAL; draw_toolbar(); dirty = 1; }
        else if (k == 'g') { tool = T_FILL; draw_toolbar(); dirty = 1; }
        else if (k >= '1' && k <= '9') { int i = k - '1'; if (i < NC) { cur = i; draw_toolbar(); dirty = 1; } }
        else if (k == '0') { cur = 9; draw_toolbar(); dirty = 1; }
        else if (k == 's') {
            if (sys_savebmp("PAINT.BMP", &FB[TB * W], W, H - TB) >= 0) scpy(msg, "saved PAINT.BMP");
            else scpy(msg, "save failed");
            draw_toolbar(); dirty = 1;
        }
        else if (k == 'p') { save_png(); draw_toolbar(); dirty = 1; }

        int mx, my, b = sys_mouse(&mx, &my);
        int down  = (b & 1) && mx >= 0 && my >= TB;
        int inbar = (b & 1) && mx >= 0 && my < TB;
        if (inbar && !wasdown) {
            int i = (mx - 3) / SW; if (i >= 0 && i < NC && i != cur) { cur = i; draw_toolbar(); dirty = 1; }
        } else if (down) {
            unsigned c = PAL[cur];
            if (!wasdown) undo_push();
            if (!wasdown && tool != T_FREE && tool != T_FILL) { sx = mx; sy = my; canvas_copy(&BK[TB * W], &FB[TB * W]); }
            if (tool == T_FREE) {
                if (wasdown) seg(lx, ly, mx, my, brush, c); else disc(mx, my, brush, c);
                dirty = 1;
            } else if (tool == T_FILL) {
                if (!wasdown) { flood(mx, my, c); dirty = 1; }
            } else if (!wasdown || mx != lx || my != ly) {
                canvas_copy(&FB[TB * W], &BK[TB * W]);
                if (tool == T_LINE) seg(sx, sy, mx, my, brush, c);
                else if (tool == T_RECT) { seg(sx, sy, mx, sy, brush, c); seg(mx, sy, mx, my, brush, c); seg(mx, my, sx, my, brush, c); seg(sx, my, sx, sy, brush, c); }
                else if (tool == T_BOX)  cfill(sx, sy, mx, my, c);
                else if (tool == T_OVAL) oval(sx, sy, mx, my, brush, c);
                dirty = 1;
            }
            lx = mx; ly = my;
        }
        wasdown = down;

        if (dirty) sys_gfx_blit(FB);
        sys_sleep(8);
    }
    return 0;
}
