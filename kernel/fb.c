#include "fb.h"
#include "font.h"
#include "pci.h"
#include "vmm.h"
#include "pmm.h"
#include "io.h"
#include "string.h"
#include "vfs.h"
#include "image.h"
#include "kheap.h"
#include "bochs_vbe.h"

static volatile uint32_t *lfb;
static uint32_t *target;
static int fb_w, fb_h;
static int fb_stride;

void fb_repoint(uint64_t base, int w, int h) {
    uint64_t bytes = (uint64_t)w * (uint64_t)h * 4u;
    for (uint64_t off = 0; off < bytes; off += PAGE_SIZE)
        vmm_map(base + off, base + off, PTE_WRITABLE);
    lfb  = (volatile uint32_t *)(uintptr_t)base;
    fb_w = w;
    fb_h = h;
    fb_stride = w;
}

int fb_init(uint16_t width, uint16_t height) {
    return bochs_vbe_set_mode(width, height);
}

int fb_init_mb(uint64_t base, int w, int h, int pitch, int bpp) {
    if (!base || w <= 0 || h <= 0 || bpp != 32 || (pitch & 3) || pitch < w * 4)
        return -1;
    uint64_t bytes = (uint64_t)pitch * (uint64_t)h;
    for (uint64_t off = 0; off < bytes; off += PAGE_SIZE)
        vmm_map(base + off, base + off, PTE_WRITABLE);
    lfb = (volatile uint32_t *)(uintptr_t)base;
    fb_w = w; fb_h = h; fb_stride = pitch / 4;
    return 0;
}

int fb_width(void)  { return fb_w; }
int fb_height(void) { return fb_h; }

static int clip_x0 = 0, clip_y0 = 0, clip_x1 = 0x7fffffff, clip_y1 = 0x7fffffff;
void fb_set_clip(int x0, int y0, int x1, int y1) { clip_x0 = x0; clip_y0 = y0; clip_x1 = x1; clip_y1 = y1; }
void fb_reset_clip(void) { clip_x0 = 0; clip_y0 = 0; clip_x1 = 0x7fffffff; clip_y1 = 0x7fffffff; }

void fb_pixel(int x, int y, uint32_t color) {
    if (x < clip_x0 || x >= clip_x1 || y < clip_y0 || y >= clip_y1) return;
    if ((unsigned)x < (unsigned)fb_w && (unsigned)y < (unsigned)fb_h) {
        if (target) target[y * fb_w + x] = color;
        else        lfb[y * fb_w + x]    = color;
    }
}

uint32_t fb_get_pixel(int x, int y) {
    if ((unsigned)x < (unsigned)fb_w && (unsigned)y < (unsigned)fb_h)
        return (target ? target[y * fb_w + x] : lfb[y * fb_w + x]) & 0xFFFFFF;
    return 0;
}

void fb_set_target(uint32_t *backbuffer) {
    target = backbuffer;
}

static uint32_t *fb_shadow;
static int       fb_shadow_ok;
void fb_present_force(void) {
    if (!target) return;
    if (fb_stride == fb_w) { memcpy((void *)lfb, target, (size_t)fb_w * fb_h * 4); return; }
    for (int y = 0; y < fb_h; y++)
        memcpy((void *)(lfb + (size_t)y * fb_stride), target + (size_t)y * fb_w, (size_t)fb_w * 4);
}
void fb_present(void) {
    if (!target) return;
    if (!fb_shadow) {
        fb_shadow = (uint32_t *)kmalloc((size_t)fb_w * fb_h * 4);
        fb_shadow_ok = 0;
    }
    if (!fb_shadow) { fb_present_force(); return; }
    if (!fb_shadow_ok) {
        fb_present_force();
        memcpy(fb_shadow, target, (size_t)fb_w * fb_h * 4);
        fb_shadow_ok = 1;
        return;
    }
    for (int y = 0; y < fb_h; y++) {
        const uint32_t *src = target    + (size_t)y * fb_w;
        uint32_t       *shd = fb_shadow + (size_t)y * fb_w;
        if (memcmp(shd, src, (size_t)fb_w * 4) == 0) continue;
        memcpy((void *)(lfb + (size_t)y * fb_stride), src, (size_t)fb_w * 4);
        memcpy(shd, src, (size_t)fb_w * 4);
    }
}

#define SHOT_W 512
#define SHOT_H 384
static uint8_t g_shot[54 + SHOT_W * SHOT_H * 3];
int fb_save_bmp(const char *name) {
    if (!lfb || fb_w < 1 || fb_h < 1) return -1;
    const volatile uint32_t *src = lfb;
    int ow = fb_w < SHOT_W ? fb_w : SHOT_W;
    int oh = fb_h < SHOT_H ? fb_h : SHOT_H;
    int sx = fb_w / ow, sy = fb_h / oh;
    int row = ow * 3;
    long datasz = (long)row * oh, total = 54 + datasz;
    uint8_t *h = g_shot;
    for (int i = 0; i < 54; i++) h[i] = 0;
    h[0] = 'B'; h[1] = 'M';
    h[2] = total; h[3] = total >> 8; h[4] = total >> 16; h[5] = total >> 24;
    h[10] = 54;
    h[14] = 40;
    h[18] = ow; h[19] = ow >> 8; h[20] = ow >> 16; h[21] = ow >> 24;
    h[22] = oh; h[23] = oh >> 8; h[24] = oh >> 16; h[25] = oh >> 24;
    h[26] = 1;
    h[28] = 24;
    h[34] = datasz; h[35] = datasz >> 8; h[36] = datasz >> 16; h[37] = datasz >> 24;
    uint8_t *px = g_shot + 54;
    for (int oy = 0; oy < oh; oy++) {
        int iy = (oh - 1 - oy) * sy;
        if (iy >= fb_h) iy = fb_h - 1;
        uint8_t *r = px + (long)oy * row;
        for (int ox = 0; ox < ow; ox++) {
            int ix = ox * sx; if (ix >= fb_w) ix = fb_w - 1;
            uint32_t c = src[(long)iy * fb_w + ix];
            r[ox*3+0] = c & 0xff;
            r[ox*3+1] = (c >> 8) & 0xff;
            r[ox*3+2] = (c >> 16) & 0xff;
        }
    }
    return vfs_write(name, g_shot, (unsigned long)total) < 0 ? -1 : 0;
}

int fb_save_bmp_buf(const char *name, const uint32_t *src, int w, int h) {
    if (!src || w < 1 || h < 1) return -1;
    if ((long)w * h > 4000000L) return -1;
    int row = w * 3;
    int pad = (4 - (row & 3)) & 3;
    int stride = row + pad;
    long datasz = (long)stride * h, total = 54 + datasz;
    uint8_t *buf = kmalloc((unsigned long)total);
    if (!buf) return -1;
    uint8_t *hd = buf;
    for (int i = 0; i < 54; i++) hd[i] = 0;
    hd[0] = 'B'; hd[1] = 'M';
    hd[2] = total; hd[3] = total >> 8; hd[4] = total >> 16; hd[5] = total >> 24;
    hd[10] = 54;
    hd[14] = 40;
    hd[18] = w; hd[19] = w >> 8; hd[20] = w >> 16; hd[21] = w >> 24;
    hd[22] = h; hd[23] = h >> 8; hd[24] = h >> 16; hd[25] = h >> 24;
    hd[26] = 1;
    hd[28] = 24;
    hd[34] = datasz; hd[35] = datasz >> 8; hd[36] = datasz >> 16; hd[37] = datasz >> 24;
    uint8_t *px = buf + 54;
    for (int oy = 0; oy < h; oy++) {
        int iy = h - 1 - oy;
        uint8_t *r = px + (long)oy * stride;
        for (int ox = 0; ox < w; ox++) {
            uint32_t c = src[(long)iy * w + ox];
            r[ox*3+0] = c & 0xff;
            r[ox*3+1] = (c >> 8) & 0xff;
            r[ox*3+2] = (c >> 16) & 0xff;
        }
        for (int p = 0; p < pad; p++) r[row + p] = 0;
    }
    int rc = vfs_write(name, buf, (unsigned long)total) < 0 ? -1 : 0;
    kfree(buf);
    return rc;
}

int fb_save_png(const char *name) {
    if (!lfb || fb_w < 1 || fb_h < 1) return -1;
    const volatile uint32_t *src = lfb;
    int ow = fb_w < SHOT_W ? fb_w : SHOT_W;
    int oh = fb_h < SHOT_H ? fb_h : SHOT_H;
    int sx = fb_w / ow, sy = fb_h / oh;
    long rgbsz = (long)ow * oh * 3;
    long rowsz = (1 + (long)ow * 3) * oh;
    long outsz = rowsz + rowsz / 2 + 1024;
    uint8_t *rgb = kmalloc((unsigned long)rgbsz);
    uint8_t *out = kmalloc((unsigned long)outsz);
    if (!rgb || !out) { if (rgb) kfree(rgb); if (out) kfree(out); return -1; }
    for (int oy = 0; oy < oh; oy++) {
        int iy = oy * sy; if (iy >= fb_h) iy = fb_h - 1;
        uint8_t *r = rgb + (long)oy * ow * 3;
        for (int ox = 0; ox < ow; ox++) {
            int ix = ox * sx; if (ix >= fb_w) ix = fb_w - 1;
            uint32_t c = src[(long)iy * fb_w + ix];
            r[ox*3+0] = (c >> 16) & 0xff;
            r[ox*3+1] = (c >> 8) & 0xff;
            r[ox*3+2] = c & 0xff;
        }
    }
    int n = png_encode(rgb, ow, oh, out, (int)outsz);
    int rc = (n > 0 && vfs_write(name, out, (unsigned long)n) >= 0) ? 0 : -1;
    kfree(rgb); kfree(out);
    return rc;
}

void fb_present_rect(int x, int y, int w, int h) {
    if (!target) return;
    if (x < 0) { w += x; x = 0; }
    if (y < 0) { h += y; y = 0; }
    if (x + w > fb_w) w = fb_w - x;
    if (y + h > fb_h) h = fb_h - y;
    if (w <= 0 || h <= 0) return;
    for (int j = 0; j < h; j++)
        memcpy((void *)(lfb + (size_t)(y + j) * fb_stride + x),
               target + (size_t)(y + j) * fb_w + x, (size_t)w * 4);
}

void fb_clear(uint32_t color) {
    for (int i = 0; i < fb_w * fb_h; i++)
        lfb[i] = color;
}

void fb_fill_rect(int x, int y, int w, int h, uint32_t color) {
    if (x < 0) { w += x; x = 0; }
    if (y < 0) { h += y; y = 0; }
    if (x + w > fb_w) w = fb_w - x;
    if (y + h > fb_h) h = fb_h - y;
    if (x < clip_x0) { w -= (clip_x0 - x); x = clip_x0; }
    if (y < clip_y0) { h -= (clip_y0 - y); y = clip_y0; }
    if (x + w > clip_x1) w = clip_x1 - x;
    if (y + h > clip_y1) h = clip_y1 - y;
    if (w <= 0 || h <= 0) return;
    uint32_t *dst = target ? target : (uint32_t *)lfb;
    for (int j = 0; j < h; j++) {
        uint32_t *row = dst + (size_t)(y + j) * fb_w + x;
        for (int i = 0; i < w; i++) row[i] = color;
    }
}

void fb_darken_rect(int x, int y, int w, int h, int pct) {
    if (x < 0) { w += x; x = 0; }
    if (y < 0) { h += y; y = 0; }
    if (x + w > fb_w) w = fb_w - x;
    if (y + h > fb_h) h = fb_h - y;
    if (x < clip_x0) { w -= (clip_x0 - x); x = clip_x0; }
    if (y < clip_y0) { h -= (clip_y0 - y); y = clip_y0; }
    if (x + w > clip_x1) w = clip_x1 - x;
    if (y + h > clip_y1) h = clip_y1 - y;
    if (w <= 0 || h <= 0) return;
    uint32_t *dst = target ? target : (uint32_t *)lfb;
    for (int j = 0; j < h; j++) {
        uint32_t *row = dst + (size_t)(y + j) * fb_w + x;
        for (int i = 0; i < w; i++) {
            uint32_t p = row[i];
            uint32_t r = ((p >> 16) & 0xFF) * pct / 100, g = ((p >> 8) & 0xFF) * pct / 100, b = (p & 0xFF) * pct / 100;
            row[i] = r << 16 | g << 8 | b;
        }
    }
}

void fb_blit_scaled(int x, int y, const uint32_t *src, int sw, int sh, int scale) {
    int dw = sw * scale, dh = sh * scale;
    if (scale >= 1 &&
        x >= clip_x0 && y >= clip_y0 && x + dw <= clip_x1 && y + dh <= clip_y1 &&
        x >= 0 && y >= 0 && x + dw <= fb_w && y + dh <= fb_h) {
        uint32_t *dst = target ? target : (uint32_t *)lfb;
        for (int sy = 0; sy < sh; sy++) {
            uint32_t *row0 = dst + (size_t)(y + sy * scale) * fb_w + x;
            const uint32_t *srow = src + (size_t)sy * sw;
            if (scale == 1) {
                for (int sx = 0; sx < sw; sx++) row0[sx] = srow[sx] & 0xFFFFFF;
            } else {
                for (int sx = 0; sx < sw; sx++) {
                    uint32_t c = srow[sx] & 0xFFFFFF;
                    uint32_t *p = row0 + (size_t)sx * scale;
                    for (int k = 0; k < scale; k++) p[k] = c;
                }
                for (int oy = 1; oy < scale; oy++)
                    memcpy(dst + (size_t)(y + sy * scale + oy) * fb_w + x, row0, (size_t)dw * 4);
            }
        }
        return;
    }
    for (int yy = 0; yy < sh; yy++)
        for (int xx = 0; xx < sw; xx++) {
            uint32_t px = src[(size_t)yy * sw + xx] & 0xFFFFFF;
            if (scale == 1) { fb_pixel(x + xx, y + yy, px); continue; }
            for (int oy = 0; oy < scale; oy++)
                for (int ox = 0; ox < scale; ox++)
                    fb_pixel(x + xx * scale + ox, y + yy * scale + oy, px);
        }
}

void fb_row(int x, int y, int w, const uint32_t *colors) {
    if (y >= clip_y0 && y < clip_y1 && x >= clip_x0 && x + w <= clip_x1 &&
        y >= 0 && y < fb_h && x >= 0 && x + w <= fb_w) {
        uint32_t *dst = target ? target : (uint32_t *)lfb;
        uint32_t *row = dst + (size_t)y * fb_w + x;
        for (int i = 0; i < w; i++) row[i] = colors[i];
        return;
    }
    for (int i = 0; i < w; i++) fb_pixel(x + i, y, colors[i]);
}

void fb_glyph(int x, int y, char c, uint32_t fg, uint32_t bg) {
    unsigned char uc = (unsigned char)c;
    const unsigned char *g = font_row(uc);
    if (x >= clip_x0 && y >= clip_y0 && x + font_width <= clip_x1 && y + font_height <= clip_y1 &&
        x >= 0 && y >= 0 && x + font_width <= fb_w && y + font_height <= fb_h) {
        uint32_t *dst = target ? target : (uint32_t *)lfb;
        for (int row = 0; row < font_height; row++) {
            uint32_t *p = dst + (size_t)(y + row) * fb_w + x;
            unsigned bits = g[row];
            for (int col = 0; col < font_width; col++)
                p[col] = (bits & (0x80 >> col)) ? fg : bg;
        }
        return;
    }
    for (int row = 0; row < font_height; row++)
        for (int col = 0; col < font_width; col++)
            fb_pixel(x + col, y + row, (g[row] & (0x80 >> col)) ? fg : bg);
}

void fb_glyph_fg(int x, int y, char c, uint32_t fg) {
    unsigned char uc = (unsigned char)c;
    const unsigned char *g = font_row(uc);
    if (x >= clip_x0 && y >= clip_y0 && x + font_width <= clip_x1 && y + font_height <= clip_y1 &&
        x >= 0 && y >= 0 && x + font_width <= fb_w && y + font_height <= fb_h) {
        uint32_t *dst = target ? target : (uint32_t *)lfb;
        for (int row = 0; row < font_height; row++) {
            uint32_t *p = dst + (size_t)(y + row) * fb_w + x;
            unsigned bits = g[row];
            for (int col = 0; col < font_width; col++)
                if (bits & (0x80 >> col)) p[col] = fg;
        }
        return;
    }
    for (int row = 0; row < font_height; row++)
        for (int col = 0; col < font_width; col++)
            if (g[row] & (0x80 >> col)) fb_pixel(x + col, y + row, fg);
}

void fb_text(int x, int y, const char *s, uint32_t color, int scale) {
    for (int i = 0; s[i]; i++) {
        unsigned char uc = (unsigned char)s[i];
        const unsigned char *g = font_row(uc);
        for (int row = 0; row < font_height; row++)
            for (int col = 0; col < font_width; col++)
                if (g[row] & (0x80 >> col))
                    fb_fill_rect(x + i * font_width * scale + col * scale,
                                 y + row * scale, scale, scale, color);
    }
}

void fb_scroll(int px, uint32_t bg) {
    memmove((void *)lfb, (void *)(lfb + (size_t)px * fb_w), (size_t)(fb_h - px) * fb_w * 4);
    for (int y = fb_h - px; y < fb_h; y++)
        for (int x = 0; x < fb_w; x++)
            lfb[y * fb_w + x] = bg;
}
