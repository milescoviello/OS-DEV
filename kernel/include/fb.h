#pragma once
#include <stdint.h>

int  display_console_start(int wanted_width, int wanted_height);
void fbcon_stats(uint64_t *chars, uint64_t *lines, uint64_t *scrolls, uint64_t *cyc_glyph, uint64_t *cyc_scroll);

int      fb_init_mb(uint64_t base, int w, int h, int pitch, int bpp);
int      fb_width(void);
int      fb_height(void);
int      fb_save_png(const char *name);
void     fb_pixel(int x, int y, uint32_t color);
uint32_t fb_get_pixel(int x, int y);
void     fb_fill_rect(int x, int y, int w, int h, uint32_t color);
void     fb_blit_scaled(int x, int y, const uint32_t *src, int sw, int sh, int scale);
void     fb_set_clip(int x0, int y0, int x1, int y1);
void     fb_reset_clip(void);
void     fb_glyph_fg(int x, int y, char c, uint32_t fg);
void     fb_text(int x, int y, const char *s, uint32_t color, int scale);
void     fb_set_target(uint32_t *backbuffer);
void     fb_present(void);
void     fb_present_rect(int x, int y, int w, int h);

void svga_init(void);
void svga_selftest(void);

void     virtio_gpu_init(void);
void     virtio_gpu_selftest(void);
int      virtio_gpu_has_3d(void);
uint32_t virtio_gpu_capset_id(void);
uint32_t virtio_gpu_capset_size(void);
int virtio_gpu_get_capset(uint32_t id, uint32_t ver, void *out, uint32_t out_len);
int virtio_gpu_ctx_create(uint32_t ctx_id, const char *name);
int virtio_gpu_ctx_destroy(uint32_t ctx_id);
int virtio_gpu_ctx_attach(uint32_t ctx_id, uint32_t res_id, int attach);
int virtio_gpu_res_create_3d(uint32_t ctx_id, uint32_t res_id, uint32_t target, uint32_t format, uint32_t bind,
                             uint32_t w, uint32_t h, uint32_t depth, uint32_t array_size, uint32_t last_level,
                             uint32_t nr_samples, uint32_t flags);
int virtio_gpu_res_unref(uint32_t res_id);
int virtio_gpu_transfer_3d(uint32_t ctx_id, uint32_t res_id, int to_host, uint32_t x, uint32_t y, uint32_t z,
                           uint32_t w, uint32_t h, uint32_t d, uint64_t offset, uint32_t level, uint32_t stride,
                           uint32_t layer_stride);
int virtio_gpu_submit_3d(uint32_t ctx_id, const void *data, uint32_t size);
int virtio_gpu_attach_backing_sg(uint32_t res_id, const uint64_t *phys, const uint32_t *len, uint32_t n);
