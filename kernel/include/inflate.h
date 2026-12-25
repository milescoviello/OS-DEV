#pragma once
#include <stdint.h>

int inflate(const uint8_t *src, int srclen, uint8_t *dst, int dstcap);

int raw_deflate(const uint8_t *src, int len, uint8_t *out, int outcap);

int gz_inflate(const uint8_t *gz, int len, uint8_t *dst, int dstcap);

int gz_deflate (const uint8_t *src, int len, uint8_t *out, int outcap);
