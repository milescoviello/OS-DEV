#pragma once
#include <stdint.h>

typedef struct {
    char     name[256];
    uint32_t size;
    int      is_dir;
} fatvol_dirent;

typedef struct { uint64_t logical, physical, length; } ext2_extent_t;

void partition_enumerate(void);
