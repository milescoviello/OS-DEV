#pragma once
#include <stdint.h>

typedef void (*tar_emit_fn)(void *ctx, const char *name, int namelen,
                            const uint8_t *data, int datalen);

int tar_extract(const uint8_t *tar, int len, tar_emit_fn emit, void *ctx);
