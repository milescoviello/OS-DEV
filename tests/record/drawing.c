// with: font fontext
#include "record.h"
#include <fb.c>

enum { WIDTH = 97, HEIGHT = 61, ROW = 104 };
static uint32_t display[ROW * HEIGHT], back[WIDTH * HEIGHT], picture[64 * 64];

int vmm_map(uint64_t virt, uint64_t phys, uint64_t flags) { (void)virt; (void)phys; (void)flags; return 0; }
long vfs_write(const char *name, const void *data, unsigned long size) { (void)name; fold(data, size); return (long)size; }
int png_encode(const uint8_t *rgb, int w, int h, uint8_t *out, int room, uint8_t *work, int size) {
    (void)out; (void)room; (void)work; (void)size;
    fold(rgb, (size_t)w * h * 3);
    return 0;
}
void *kmalloc(size_t size) { return malloc(size); }
void kfree(void *block) { free(block); }
int bochs_vbe_set_mode(int w, int h) { (void)w; (void)h; return -1; }

static int near(int size) { return (int)rng_below(size * 2) - size / 2; }

static int x, y, w, h;
static void choose_area(void) { x = near(WIDTH); y = near(HEIGHT); w = near(WIDTH); h = near(HEIGHT); }

static void draw(void) {
    choose_area();
    uint32_t color = (uint32_t)rng_next();
    switch (rng_below(9)) {
    case 0: choose_area(); fb_set_clip(x, y, w, h); break;
    case 1: fb_reset_clip(); break;
    case 2: fb_fill_rect(x, y, w, h, color); break;
    case 3: fb_glyph(x, y, (char)color, color >> 8, (uint32_t)rng_next()); break;
    case 4: fb_glyph_fg(x, y, (char)color, color >> 8); break;
    case 5: { char text[4] = { 0 };
              text[0] = (char)(33 + rng_below(90)); text[1] = (char)(33 + rng_below(90));
              fb_text(x, y, text, color, 1 + rng_below(3)); break; }
    case 6: { int sw = 1 + rng_below(40), sh = 1 + rng_below(40);
              fb_blit_scaled(x, y, picture, sw, sh, 1 + rng_below(3)); break; }
    case 7: fb_pixel(x, y, color); break;
    default: fold_number(fb_get_pixel(x, y)); break;
    }
}

int main(void) {
    rng_seed(0xD4A3);
    for (int i = 0; i < 64 * 64; i++) picture[i] = (uint32_t)rng_next();
    fb_init_mb((uint64_t)(uintptr_t)display, WIDTH, HEIGHT, ROW * 4, 32);
    fb_set_target(back);
    for (int part = 0; part < 40; part++) {
        for (int i = 0; i < 200; i++) draw();
        fold(back, sizeof back);
        if (part % 2) fb_present();
        else { choose_area(); fb_present_rect(x, y, w, h); }
        fold(display, sizeof display);
        record_fold("drawing");
    }

    fb_set_target(0);
    fb_reset_clip();
    fb_repoint((uint64_t)(uintptr_t)display, WIDTH, HEIGHT);
    for (int i = 0; i < 20; i++) {
        if (rng_below(5) == 0) fb_clear((uint32_t)rng_next());
        for (int k = 0; k < 9; k++) {
            x = near(WIDTH); y = near(HEIGHT);
            char c = (char)rng_next();
            fb_glyph(x, y, c, (uint32_t)rng_next(), 0);
        }
        int lines = rng_below(HEIGHT + 1);
        fb_scroll(lines, (uint32_t)rng_next());
        fold(display, WIDTH * HEIGHT * 4);
    }
    record_fold("scrolling");
    return 0;
}
