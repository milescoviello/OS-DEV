#pragma once
#include <stdint.h>

typedef int (*blk_read_fn)(void *ctx, uint64_t lba, uint32_t count, void *buf);
typedef int (*blk_write_fn)(void *ctx, uint64_t lba, uint32_t count, const void *buf);

typedef struct {
    char     name[256];
    uint32_t size;
    int      is_dir;
} fatvol_dirent;

typedef struct { uint64_t logical, physical, length; } ext2_extent_t;

void partition_enumerate(void);
