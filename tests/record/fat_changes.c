#include "record.h"
#define JRNL_HOST
#include "vfs.h"
#include "ata.h"
#include "rtc.h"
enum { SECTORS = 1200, VOLUME = 1100 };
static uint8_t disk[SECTORS * 512];
int ata_read(uint32_t first, uint8_t count, void *out) {
    if (first + count > SECTORS) return -1;
    memcpy(out, disk + first * 512, count * 512);
    return 0;
}
int ata_write(uint32_t first, uint8_t count, const void *data) {
    if (first + count > SECTORS) return -1;
    memcpy(disk + first * 512, data, count * 512);
    return 0;
}
void ata_cache_flush(void) {}
void kprintf(const char *format, ...) { (void)format; }
void vfs_register(struct vfs_ops *ops) { (void)ops; }
struct task;
struct task *task_self(void) { return 0; }
void task_yield(void) {}
void rtc_now(struct rtc_time *time) { memset(time, 0, sizeof *time); time->year = 1980; }
#include "journal.c"
#include "fat32.c"

static void format(int per_cluster) {
    memset(disk, 0, sizeof disk);
    static const uint8_t start[] = { 0, 2, 0, 4, 0, 2 };
    memcpy(disk + 11, start, sizeof start);
    disk[13] = per_cluster;
    uint32_t sectors = VOLUME, per_copy = 9, root = 2, links[3] = { 0x0FFFFFF8, 0xFFFFFFFF, 0x0FFFFFF8 };
    memcpy(disk + 32, &sectors, 4);
    memcpy(disk + 36, &per_copy, 4);
    memcpy(disk + 44, &root, 4);
    disk[510] = 0x55;
    disk[511] = 0xAA;
    memcpy(disk + 4 * 512, links, sizeof links);
    memcpy(disk + 13 * 512, links, sizeof links);
}

static const char *const directories[] = { "", "/", "SUB/", "/SUB/DEEP/", "OTHER/" };
static const char *const names[] = { "A.TXT", "b.txt", "SUB", "DEEP", "OTHER", "LONGNAME.BIN", "longername.html", "C", "D.D", "E1", "E2", "E3" };

static const char *make_path(char *path) {
    const char *directory = directories[rng_below(5)];
    const char *name = names[rng_below(12)];
    sprintf(path, "%s%s", directory, name);
    return path;
}

int main(void) {
    static uint8_t data[40000], out[40000];
    for (int i = 0; i < 40000; i++) data[i] = i * 7 + (i >> 8);
    rng_seed(42);
    for (int round = 0; round < 24; round++) {
        format(1 << round % 4);
        fat32_mount();
        for (int step = 0; step < 250; step++) {
            char path[64];
            long result = 0;
            uint32_t kind = rng_below(16);
            make_path(path);
            if (kind < 6) {
                uint32_t limit = rng_below(8) == 0 ? 40000 : 3000;
                uint32_t len = rng_below(limit);
                result = fat32_write_nl(path, data, len);
            } else if (kind < 9) result = fat32_delete_nl(path);
            else if (kind < 11) result = fat32_mkdir_nl(path);
            else if (kind < 12) result = fat32_rename_nl(path, names[rng_below(12)]);
            else if (kind < 13) result = fat32_chdir(directories[rng_below(5)]);
            else if (kind < 15) {
                uint64_t offset = rng_below(5000);
                uint32_t room = rng_below(9000);
                result = fat32_pread(path, out, room, offset);
                if (result > 0) fold(out, result);
            } else {
                uint64_t free_bytes, total;
                fat32_df(&free_bytes, &total);
                fold_number(free_bytes);
                fold_number(total);
            }
            fold_number(result);
            fold(disk, VOLUME * 512);
        }
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
