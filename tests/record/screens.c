// with: font fontext
#include "record.h"
#include <fb.c>

static uint32_t display[1300 * 900], picture[64 * 64];

int vmm_map(uint64_t virt, uint64_t phys, uint64_t flags) { (void)virt; (void)phys; (void)flags; return 0; }
long vfs_write(const char *name, const void *data, unsigned long size) { (void)name; fold(data, size); return (long)size; }
int png_encode(const uint8_t *rgb, int w, int h, uint8_t *out, int room, uint8_t *work, int size) {
    (void)out; (void)room; (void)work; (void)size;
    fold_number(w);
    fold(rgb, (size_t)w * h * 3);
    return 0;
}
void *kmalloc(size_t size) { return malloc(size); }
void kfree(void *block) { free(block); }
int bochs_vbe_set_mode(int w, int h) { (void)w; (void)h; return -1; }

int main(void) {
    static const int sizes[][2] = { { 1300, 900 }, { 1040, 800 }, { 512, 384 }, { 320, 200 }, { 1024, 300 } };
    rng_seed(0x5C2EE);
    for (int i = 0; i < 1300 * 900; i++) display[i] = (uint32_t)rng_next();
    for (int i = 0; i < 64 * 64; i++) picture[i] = (uint32_t)rng_next();
    for (unsigned i = 0; i < sizeof sizes / sizeof sizes[0]; i++) {
        fb_repoint((uint64_t)(uintptr_t)display, sizes[i][0], sizes[i][1]);
        fb_save_bmp("");
        record_fold("screen as bmp");
        fb_save_png("");
        record_fold("screen for png");
    }
    for (int w = 1; w <= 9; w++) fb_save_bmp_buf("", picture, w, 7);
    record_fold("pictures as bmp");
    return 0;
}
