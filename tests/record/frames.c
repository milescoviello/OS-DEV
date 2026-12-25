#include "record.h"
#include <sys/mman.h>
#include "vmm.h"
#define kvirt_to_phys(address) (0x123000 - bitmap_bytes)
#define __asm__ if (0) __asm__
#include "pmm.c"
#undef __asm__

char kernel_end[8192] __attribute__((aligned(4096)));
void kprintf(const char *format, ...) { (void)format; }

int main(void) {
    struct multiboot_info *info = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_32BIT, -1, 0);
    struct multiboot_mmap_entry *entries = (void *)(info + 1);
    entries[0] = (struct multiboot_mmap_entry){ 20, 0, 0x9FC00, 1 };
    entries[1] = (struct multiboot_mmap_entry){ 20, 0x100000, 20000 * 4096ull - 0x100000, 1 };
    info->flags = MULTIBOOT_FLAG_MMAP;
    info->mmap_addr = (uint32_t)(uintptr_t)entries;
    info->mmap_length = 2 * sizeof *entries;
    pmm_init((uint64_t)info);
    static struct { uint64_t start, len; } taken[60000];
    int count = 0;
    rng_seed(23);
    for (int round = 0; round < 20; round++) {
        for (int i = 0; i < 3000; i++) {
            uint32_t kind = rng_below(8);
            if (kind < 4) {
                uint64_t frame = pmm_alloc_frame();
                fold_number((int64_t)(frame / 4096));
                if (frame) { taken[count].start = frame; taken[count++].len = 1; }
            } else if (kind == 4) {
                uint64_t len = 1 + rng_below(40), align = 1ull << rng_below(6);
                uint64_t start = pmm_alloc_contiguous(len, align);
                fold_number((int64_t)(start / 4096));
                if (start) { taken[count].start = start; taken[count++].len = len; }
            } else if (count) {
                int at = rng_below(count);
                pmm_free_contiguous(taken[at].start, taken[at].len);
                taken[at] = taken[--count];
            }
        }
        fold_number((int64_t)(pmm_free_bytes() / 4096));
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
