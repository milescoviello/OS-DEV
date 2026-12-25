#include "record.h"
void kprintf(const char *format, ...) { (void)format; }
uint64_t pmm_free_bytes(void) { return 256 * 600 * 32; }
void *kmalloc(size_t size) { return malloc(size); }
void kfree(void *block) { free(block); }
int ata_read_drive(int drive, uint32_t first, uint32_t count, void *out) { return -1; }
#define BCACHE_HOST_TEST
#include "bcache.c"

int main(void) {
    rng_seed(17);
    bcache_init();
    for (int round = 0; round < 30; round++) {
        for (uint32_t step = 0; step < 3000; step++) {
            uint32_t owner = rng_below(4) * 5;
            uint64_t sector = rng_below(round % 2 == 0 ? 100 : 900);
            uint32_t kind = rng_below(64);
            uint8_t data[512];
            if (kind == 0) bcache_inval_range(owner, sector, rng_below(500));
            else if (kind == 1 && rng_below(8) == 0) bcache_inval_owner(owner);
            else if (kind == 2 && rng_below(64) == 0) bcache_flush();
            else if (kind >= 3 && kind <= 30) { memset(data, step ^ (uint32_t)sector, sizeof data); bcache_install(owner, sector, data); }
            else fold_number(bcache_lookup(owner, sector, data) ? data[511] : -1);
        }
        uint32_t used = 0, twice = 0;
        for (uint32_t i = 0; i < g_ncap; i++) { used += g_meta[i].valid; twice += g_meta[i].valid && g_meta[i].prot; }
        fold_number(used);
        fold_number(twice);
        fold_number((int64_t)g_hits);
        fold_number((int64_t)g_miss);
        fold_number((int64_t)g_evict);
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
