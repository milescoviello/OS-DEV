#include "record.h"
#include "ata.h"
void kprintf(const char *format, ...) { (void)format; }
static uint8_t disk[40 * 512];
static struct ata_drive_info info;
int ata_identify_all(void) { return 1; }
const struct ata_drive_info *ata_drive(int drive) { (void)drive; return &info; }
int ata_read_drive(int drive, uint32_t first, uint32_t count, void *out) {
    (void)drive;
    if (first >= 40 || count > 40 - first) return -1;
    memcpy(out, disk + first * 512, count * 512);
    return 0;
}
#include "partition.c"

static uint64_t number(uint64_t sectors) {
    return rng_below(8) == 0 ? rng_next() : rng_below((uint32_t)sectors * 5 / 4);
}

int main(void) {
    rng_seed(36);
    info.present = 1;
    for (int round = 0; round < 20; round++) {
        for (int i = 0; i < 200; i++) {
            uint64_t sectors = 1000 + rng_below(100000);
            memset(disk, 0, sizeof disk);
            info.sectors = sectors;
            int is_gpt = rng_below(2) == 0;
            for (uint8_t *entry = disk + 0x1BE; entry < disk + 0x1FE; entry += 16) {
                entry[4] = is_gpt && rng_below(2) == 0 ? 0xEE : rng_below(4);
                uint32_t start = (uint32_t)number(sectors), count = (uint32_t)number(sectors);
                memcpy(entry + 8, &start, 4);
                memcpy(entry + 12, &count, 4);
            }
            if (rng_below(16) != 0) { disk[510] = 0x55; disk[511] = 0xAA; }
            uint8_t *header = disk + 512;
            memcpy(header, rng_below(16) == 0 ? "EFI PARS" : "EFI PART", 8);
            static const uint32_t sizes[] = { 128, 256, 512, 128, 128, 64, 192, 1024 };
            uint64_t first = 2 + rng_below(3);
            uint32_t entries = rng_below(150), size = sizes[rng_below(8)];
            memcpy(header + 72, &first, 8);
            memcpy(header + 80, &entries, 4);
            memcpy(header + 84, &size, 4);
            for (uint8_t *entry = disk + 1024; entry < disk + sizeof disk; entry += 128) {
                if (rng_below(4) != 0) continue;
                uint32_t place = rng_below(16);
                entry[place] = 1 + rng_below(255);
                uint64_t start = number(sectors);
                uint64_t end = rng_below(4) == 0 ? number(sectors) : start + rng_below(1000);
                memcpy(entry + 32, &start, 8);
                memcpy(entry + 40, &end, 8);
            }
            partition_t parts[16];
            int n = partition_scan(0, parts, 16);
            fold_number(partition_scheme(0));
            fold_number(n);
            for (int p = 0; p < n; p++) {
                fold_number((int64_t)parts[p].start_lba);
                fold_number((int64_t)parts[p].sectors);
                fold_number(parts[p].type);
            }
        }
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
