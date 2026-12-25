#pragma once
#include <stdint.h>

uint8_t *decode_image(const uint8_t *data, int len, int *ow, int *oh);
uint8_t *decode_svg(const uint8_t *data, int len, int *ow, int *oh);
int gif_decode_anim(const uint8_t *data, int len, uint8_t *out, int out_cap, int *w, int *h, int *delays_cs,
                    int max_frames);
int png_encode(const uint8_t *rgb, int w, int h, uint8_t *out, int outcap);
