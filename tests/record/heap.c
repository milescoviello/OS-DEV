#include "record.h"
#include <sys/mman.h>
#define KHEAP_HOST_TEST
#include "kheap.c"

int vmm_map(uint64_t virt, uint64_t phys, uint64_t flags) { (void)virt; (void)phys; (void)flags; return 0; }
uint64_t pmm_alloc_frame(void) { return 4096; }
void pmm_free_frame(uint64_t phys) { (void)phys; }

int main(void) {
    static struct { uint8_t *start; size_t len; } live[1000];
    int count = 0;
    kheap_base = (uint64_t)mmap(0, 64 << 20, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    kheap_init();
    rng_seed(17);
    for (int round = 0; round < 20; round++) {
        for (int i = 0; i < 5000; i++) {
            if (count == 0 || (count < 1000 && rng_below(2) == 0)) {
                size_t len = rng_below(50) == 0 ? rng_below(70000) : rng_below(1024);
                uint8_t *start = kmalloc(len);
                memset(start, (uint8_t)rng_next(), len);
                live[count].start = start;
                live[count++].len = len;
                fold_number((int64_t)((uint64_t)start - kheap_base));
            } else {
                int at = rng_below(count);
                kfree(live[at].start);
                live[at] = live[--count];
            }
        }
        fold_number((int64_t)(heap_end - kheap_base));
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
