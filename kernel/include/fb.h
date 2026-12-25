#pragma once
#include <stdint.h>

void desktop_run(void);

int  display_console_start(int wanted_width, int wanted_height);
void fbcon_stats(uint64_t *chars, uint64_t *lines, uint64_t *scrolls, uint64_t *cyc_glyph, uint64_t *cyc_scroll);

int      fb_init_mb(uint64_t base, int w, int h, int pitch, int bpp);

void svga_init(void);
void svga_selftest(void);

void     virtio_gpu_init(void);
void     virtio_gpu_selftest(void);
