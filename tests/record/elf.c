// with: elf
#include "record.h"
#include "elf.h"
#include <string.h>

uint64_t vmm_translate(uint64_t a) { (void)a; return 0; }
int vmm_map(uint64_t a, uint64_t b, uint64_t c) { (void)a; (void)b; (void)c; return -1; }
uint64_t pmm_alloc_frame(void) { return 0; }
void pmm_free_frame(uint64_t a) { (void)a; }

enum { SIZE = 4096, PARTS = 5 };
static uint8_t image[SIZE], changed[SIZE];

static void put(int at, uint64_t value, int size) { memcpy(image + at, &value, (size_t)size); }

static void part(int index, uint32_t kind, uint32_t access, uint64_t offset, uint64_t address, uint64_t stored, uint64_t size) {
    int at = 64 + index * 56;
    put(at, kind, 4); put(at + 4, access, 4); put(at + 8, offset, 8); put(at + 16, address, 8);
    put(at + 32, stored, 8); put(at + 40, size, 8);
}

static void build(int can_move) {
    memset(image, 0, SIZE);
    memcpy(image, "\177ELF\2\1\1", 7);
    put(16, can_move ? 3 : 2, 2); put(24, 0x1040, 8); put(32, 64, 8); put(54, 56, 2); put(56, PARTS, 2);
    uint64_t base = can_move ? 0 : 0x40000000;
    part(0, 3, 4, 0x200, base + 0x200, 28, 28);
    part(1, 1, 5, 0, base, 0x800, 0x800);
    part(2, 1, 6, 0x800, base + 0x2800, 0x700, 0x5000);
    part(3, 2, 6, 0x900, base + 0x2900, 0x100, 0x100);
    part(4, 1, 4, 0xF00, base + 0x9F00, 0x100, 0x100);
    memcpy(image + 0x200, "/lib64/ld-linux-x86-64.so.2", 28);
}

static void look(uint64_t known, uint64_t file_size) {
    elf_pt_load_t parts[8];
    unsigned long entry = 0, bias = 0, first = 0; unsigned size = 0, count = 0;
    char path[64] = "";
    int n = elf_pt_loads(changed, known, file_size, parts, 8, &entry, &bias, &first, &size, &count);
    fold_number(n);
    if (n >= 0) { fold_number((long)entry); fold_number((long)bias); }
    for (int i = 0; i < n; i++) {
        fold_number((long)parts[i].vaddr); fold_number((long)parts[i].memsz); fold_number((long)parts[i].file_off);
        fold_number((long)parts[i].filesz); fold_number(parts[i].flags & 7);
    }
    int has_path = elf_interp_path(changed, known, path, sizeof path);
    fold_number(has_path);
    if (has_path) fold(path, strlen(path));
    fold_number((long)elf_image_size(changed, known));
}

int main(void) {
    static const uint8_t values[] = { 0, 1, 2, 3, 0x38, 0x40, 0x7F, 0x80, 0xFF };
    rng_seed(48);
    for (int can_move = 0; can_move < 2; can_move++) {
        build(can_move);
        for (int round = 0; round < 40; round++) {
            for (int i = 0; i < 1000; i++) {
                memcpy(changed, image, SIZE);
                for (uint32_t change = rng_below(4); change > 0; change--) {
                    uint32_t at = rng_below(64 + PARTS * 56);
                    changed[at] = values[rng_below(sizeof values)];
                }
                uint64_t known = rng_below(4) ? SIZE : rng_below(SIZE);
                look(known, rng_below(4) ? SIZE : rng_below(2 * SIZE));
            }
            char title[32];
            snprintf(title, sizeof title, "%s %d", can_move ? "movable" : "fixed", round);
            record_fold(title);
        }
    }
    return 0;
}
