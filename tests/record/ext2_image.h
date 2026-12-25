#include "record.h"
#include <sys/mman.h>
#include "ext2.c"

enum { NOW = 1700000000 };
static uint32_t now(void) { return NOW; }

static uint8_t *disk;
static uint64_t disk_sectors;
static int read_disk(void *context, uint64_t first, uint32_t count, void *out) {
    if (first + count > disk_sectors) return -1;
    memcpy(out, disk + first * 512, count * 512ul);
    return 0;
}
static int write_disk(void *context, uint64_t first, uint32_t count, const void *data) {
    if (first + count > disk_sectors) return -1;
    memcpy(disk + first * 512, data, count * 512ul);
    return 0;
}
#define ON read_disk, 0, 0
#define CHANGE read_disk, write_disk, 0, 0

typedef struct { uint32_t block_size, inode_size, has_extents, blocks, blocks_per_group, inodes_per_group, full_groups; } shape;

static void put(uint64_t at, uint32_t value, int len) { memcpy(disk + at, &value, len); }
static void use(uint64_t bitmap, uint32_t count) {
    for (uint32_t i = 0; i < count; i++) disk[bitmap + i / 8] |= 1 << i % 8;
}

static void format(shape s) {
    static uint64_t mapped;
    uint64_t bs = s.block_size, bytes = s.blocks * bs;
    if (disk) munmap(disk, mapped);
    disk = mmap(0, mapped = bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
    disk_sectors = bytes / 512;
    uint32_t first = bs == 1024, all = s.blocks - first;
    uint32_t groups = (all + s.blocks_per_group - 1) / s.blocks_per_group;
    uint32_t table_blocks = (s.inodes_per_group * s.inode_size + bs - 1) / bs;
    uint32_t free_blocks = 0, free_inodes = 0;
    uint64_t descriptors = (first + 1) * bs;
    for (uint32_t g = 0; g < groups; g++) {
        uint32_t start = first + g * s.blocks_per_group, count = all - g * s.blocks_per_group;
        if (count > s.blocks_per_group) count = s.blocks_per_group;
        uint32_t meta = start + (g == 0 ? 2 : 0), used = meta + 2 + table_blocks - start, inodes = 0;
        if (g == 0) used++, inodes = 10;
        if (g < s.full_groups) used = count;
        use(meta * bs, used);
        use((meta + 1) * bs, inodes);
        uint64_t d = descriptors + g * 32;
        put(d, meta, 4);
        put(d + 4, meta + 1, 4);
        put(d + 8, meta + 2, 4);
        put(d + 12, count - used, 2);
        put(d + 14, s.inodes_per_group - inodes, 2);
        put(d + 16, g == 0, 2);
        free_blocks += count - used;
        free_inodes += s.inodes_per_group - inodes;
    }
    uint32_t words[][2] = {
        { 0, groups * s.inodes_per_group }, { 4, s.blocks }, { 12, free_blocks }, { 16, free_inodes }, { 20, first },
        { 24, bs / 2048 }, { 32, s.blocks_per_group }, { 40, s.inodes_per_group }, { 56, 0xEF53 }, { 76, 1 }, { 84, 11 },
        { 88, s.inode_size }, { 96, s.has_extents ? 0x42 : 2 },
    };
    for (unsigned i = 0; i < sizeof words / sizeof *words; i++) put(1024 + words[i][0], words[i][1], 4);
    uint32_t table = first + 4, root = table + table_blocks;
    uint64_t inode = table * bs + s.inode_size;
    put(inode, 0x41ED, 2);
    put(inode + 4, bs, 4);
    put(inode + 26, 2, 2);
    put(inode + 28, bs / 512, 4);
    put(inode + 40, root, 4);
    uint64_t entry = root * bs;
    put(entry, 2, 4);
    put(entry + 4, 12 | 1 << 16 | 2 << 24, 4);
    put(entry + 8, '.', 4);
    put(entry + 12, 2, 4);
    put(entry + 16, (bs - 12) | 2 << 16 | 2u << 24, 4);
    put(entry + 20, '.' | '.' << 8, 4);
}

static const char *const directories[] = { "", "/", "sub/", "/sub/deep/", "other/", "link/" };
static const char *const names[] = {
    "a", "b.txt", "sub", "deep", "other", "link", "a name with spaces.html", "c", "d.d", "e1", "e2",
    "a-long-name-that-takes-much-of-a-directory-block-0123456789-0123456789-0123456789-0123456789-0123456789",
};
static const char *make_path(char *path) {
    const char *directory = directories[rng_below(6)];
    const char *name = names[rng_below(12)];
    sprintf(path, "%s%s", directory, name);
    return path;
}
static uint8_t content[600000];
static void make_content(void) {
    for (unsigned i = 0; i < sizeof content; i++) content[i] = i * 7 + (i >> 8) + 1;
}

static void fold_file(const char *path, uint64_t offset, uint32_t room) {
    static uint8_t out[600000];
    long len = ext2_pread(ON, path, out, room, offset);
    fold_number(len);
    if (len > 0) fold(out, len);
}
static void fold_stat(const char *path) {
    uint32_t size, inode, modified, links, mode;
    int is_directory;
    int result = ext2_stat_path(ON, path, &size, &is_directory, &inode, &modified, &links, &mode);
    fold_number(result);
    if (result < 0) return;
    uint32_t all[] = { size, is_directory, inode, modified, links, mode };
    for (int i = 0; i < 6; i++) fold_number(all[i]);
}
static void fold_list(const char *path) {
    static fatvol_dirent entries[64];
    int count = ext2_list_path(ON, path, entries, 64);
    fold_number(count);
    for (int i = 0; i < count; i++) {
        fold(entries[i].name, strlen(entries[i].name));
        fold_number(entries[i].is_dir);
        fold_number(entries[i].size);
    }
}
static void fold_runs(const char *path) {
    static ext2_extent_t runs[64];
    int count = ext2_fiemap(ON, path, runs, 64);
    fold_number(count);
    for (int i = 0; i < count; i++) {
        fold_number(runs[i].logical);
        fold_number(runs[i].physical);
        fold_number(runs[i].length);
    }
}
static void fold_attributes(const char *path) {
    static char out[4096];
    long len = ext2_listxattr(ON, path, out, sizeof out);
    fold_number(len);
    if (len > 0) fold(out, len);
}
static void fold_link(const char *path) {
    char target[64];
    long len = ext2_readlink_path(ON, path, target, sizeof target);
    fold_number(len);
    if (len >= 0) fold(target, len);
}
