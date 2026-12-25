#pragma once
#include <stdint.h>

#define BCACHE_OWNER_ATA(drive) ((uint32_t)(drive))

void bcache_init(void);
void bcache_selftest(void);

int  bcache_lookup(uint32_t owner, uint64_t lba, void *buf);
void bcache_install(uint32_t owner, uint64_t lba, const void *buf);
void bcache_inval_range(uint32_t owner, uint64_t lba, uint32_t count);
void bcache_flush(void);
int  bcache_stats(char *out, int max);
void bcache_counts(uint64_t *hits, uint64_t *miss);
