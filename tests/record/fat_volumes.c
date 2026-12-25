#include "record.h"
#include "ata.h"
void kprintf(const char *format, ...) { (void)format; }
int ata_identify_all(void) { return 0; }
const struct ata_drive_info *ata_drive(int drive) { (void)drive; return 0; }
int ata_read_drive(int drive, uint32_t first, uint32_t count, void *out) { return -1; }
#include "partition.c"

static uint64_t seed;
static uint32_t sectors_per_copy, sectors_per_cluster, sectors;
static uint64_t mix(uint64_t kind, uint64_t number) {
    uint64_t mixed = (seed + (kind << 32) + number) * 0x9E3779B97F4A7C15ull;
    mixed = (mixed ^ mixed >> 30) * 0xBF58476D1CE4E5B9ull;
    mixed = (mixed ^ mixed >> 27) * 0x94D049BB133111EBull;
    return mixed ^ mixed >> 31;
}
static void make_entry(uint64_t number, uint8_t *entry) {
    static const char *const names[] = {
        "HELLO   TXT", "A          ", "SUB        ", "..         ", ".          ", "README  MAR", "LONGNAMEBIN", "X       Y  ",
    };
    uint64_t mixed = mix(6, number), kind = mixed % 8;
    memcpy(entry, names[kind], 11);
    entry[11] = (mixed >> 8 & 3) == 0 || (kind >= 1 && kind < 5) ? 0x10 : 0x20;
    switch (mixed >> 16 & 31) {
    case 0: entry[0] = 0; break;
    case 1: case 2: entry[0] = 0xE5; break;
    case 3: entry[11] = 0x0F; break;
    case 4: entry[11] = 0x08; break;
    }
    uint32_t cluster = (mixed >> 24 & 15) == 0 ? 0 : 2 + (uint32_t)(mixed >> 32) % 40, size = (uint32_t)(mixed >> 40) % 9000;
    uint16_t high = cluster >> 16, low = cluster;
    memcpy(entry + 20, &high, 2);
    memcpy(entry + 26, &low, 2);
    memcpy(entry + 28, &size, 4);
}
static uint32_t make_link(uint64_t cluster) {
    uint64_t mixed = mix(5, cluster);
    return mixed % 8 < 2 ? 0x0FFFFFFF : mixed % 8 == 2 ? 2 + (uint32_t)(mixed >> 32) % 60 : (uint32_t)cluster + 1;
}
static int read_sector(void *context, uint64_t first, uint32_t count, void *buffer) {
    uint8_t *out = buffer;
    uint64_t data = 32 + 2 * sectors_per_copy;
    memset(out, 0, 512);
    if (first == 0) {
        out[12] = 2;
        out[13] = sectors_per_cluster;
        out[14] = 32;
        out[16] = 2;
        memcpy(out + 32, &sectors, 4);
        memcpy(out + 36, &sectors_per_copy, 4);
        out[44] = 2;
        out[510] = 0x55;
        out[511] = 0xAA;
    } else if (first >= 2000 || first < 32) {
        return -1;
    } else if (first < data) {
        for (int i = 0; i < 128; i++) { uint32_t link = make_link((first - 32) * 128 + i); memcpy(out + i * 4, &link, 4); }
    } else {
        for (int i = 0; i < 16; i++) make_entry(first * 16 + i, out + i * 32);
    }
    return 0;
}

int main(void) {
    static const char *const paths[] = {
        "", "/", "hello.txt", "/Sub", "sub/hello.txt", "sub/../hello.txt", "a/sub/", "sub/./readme.markdown", "nothing.txt",
        "a/a/a/longnamexyz.bin", "x.y/", "x.y", "hello.txt/.", "a/../../sub", "a//sub//x.y",
    };
    static fatvol_dirent entries[64];
    static uint8_t content[5000];
    for (int round = 0; round < 20; round++) {
        for (int i = 0; i < 100; i++) {
            seed = round * 100 + i;
            sectors_per_copy = 1 + mix(1, 0) % 3;
            sectors_per_cluster = 1 << mix(2, 0) % 4;
            sectors = mix(3, 0) % 8 == 0 ? 10 : 40 + (uint32_t)(mix(4, 0) % 3000);
            for (int p = 0; p < 15; p++) {
                uint32_t size = 0;
                int is_directory = 0;
                int is_found = fatvol_stat_path(read_sector, 0, 0, paths[p], &size, &is_directory) == 0;
                fold_number(is_found ? is_directory : -1);
                fold_number(is_found ? size : 0);
                int n = fatvol_list_path(read_sector, 0, 0, paths[p], entries, 64);
                for (int e = 0; e < n; e++) {
                    fold(entries[e].name, strlen(entries[e].name));
                    fold_number(entries[e].is_dir);
                    fold_number(entries[e].size);
                }
                memset(content, 0, sizeof content);
                fold_number(fatvol_read_path(read_sector, 0, 0, paths[p], content, sizeof content));
                fold(content, sizeof content);
            }
        }
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
