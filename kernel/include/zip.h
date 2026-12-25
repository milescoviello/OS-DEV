#pragma once
#include <stdint.h>

typedef void (*zip_emit_fn)(void *ctx, const char *name, int namelen,
                            const uint8_t *data, int datalen);

int zip_extract(const uint8_t *zip, int ziplen,
                zip_emit_fn emit, void *ctx,
                uint8_t *scratch, int scratchcap);
