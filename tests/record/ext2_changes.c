// fixed: ext2.c s/^static void grp_dirs(ext2_t \*v, uint32_t ino, int delta);/&\nstatic void xa_drop_block(ext2_t *v, uint8_t *inode);/
// fixed: ext2.c s/^    e_wr32(inode + 20, ext2_clock ? ext2_clock() : 1700000000u);/&\n    xa_drop_block(\&v, inode);/
// fixed: ext2.c s/else { free_inode_blocks(&v, tin); free_inode_num(&v, tgt); }/else { free_inode_blocks(\&v, tin); xa_drop_block(\&v, tin); e_wr16(tin + 26, 0); e_wr32(tin + 20, ext2_clock()); e_wr32(tin + 28, 0); for (int i = 0; i < 15; i++) e_wr32(tin + 40 + i * 4, 0); write_inode(\&v, tgt, tin); free_inode_num(\&v, tgt); }/
// fixed: ext2.c s/^    e_wr32(inode + 28, isectors);/    e_wr32(inode + 28, isectors + (e_rd32(inode + 104) ? v.block_size \/ 512 : 0));/
// fixed: ext2.c s/^\( *\)e_wr16(ib + 2, 0);/\1e_wr16(ib + 16, 0); e_wr16(ib + 2, 0);/
#include "ext2_image.h"

static const char *const attributes[] = { "user.a", "user.comment", "user.b", "system.c" };

/* The C handles only one extent, and only one that starts the file, when it takes blocks away. */
static int is_simple(const char *path) {
    ext2_t v;
    uint8_t inode[256];
    int is_directory;
    ext2_open(ON, &v);
    if (!walk(&v, path, inode, &is_directory) || !(e_rd32(inode + 32) & EXT4_EXTENTS_FL)) return 1;
    uint32_t count = e_rd16(inode + 42);
    return count == 0 || (count == 1 && e_rd32(inode + 52) == 0);
}

static long change(uint32_t kind, const char *path, uint32_t block_size) {
    char other[200];
    if (kind < 4) {
        uint32_t limit = rng_below(8) == 0 ? 12 * block_size : 3000;
        return ext2_write_path(CHANGE, path, content, rng_below(limit));
    }
    if (kind < 7) {
        static const uint32_t starts[] = { 0, 5000, 20000, 300000 };
        uint32_t start = starts[rng_below(4)];
        uint32_t offset = start + rng_below(5000);
        return ext2_pwrite_path(CHANGE, path, offset, content + 9, rng_below(9000));
    }
    if (kind < 9) return ext2_unlink_path(CHANGE, path);
    if (kind < 10) return ext2_mkdir_path(CHANGE, path);
    if (kind < 11) return ext2_symlink_path(CHANGE, path, make_path(other));
    if (kind < 12) return ext2_link_path(CHANGE, path, make_path(other));
    if (kind < 14) return ext2_rename_path(CHANGE, path, make_path(other));
    if (kind < 15) {
        make_path(other);
        return ext2_rename2_path(CHANGE, path, other, 1 + rng_below(2));
    }
    if (kind < 16) {
        uint32_t size = rng_below(20000);
        return is_simple(path) ? ext2_truncate_path(CHANGE, path, size) : -3;
    }
    if (kind < 17) {
        uint32_t offset = rng_below(20) * block_size, len = (1 + rng_below(12)) * block_size;
        return is_simple(path) ? ext2_punch_hole(CHANGE, path, offset, len) : -3;
    }
    if (kind < 18) return ext2_utimes_path(CHANGE, path, 5, 6) + ext2_chmod_path(CHANGE, path, 0751) + ext2_chown_path(CHANGE, path, 7, -1);
    const char *name = attributes[rng_below(4)];
    if (kind < 20) return ext2_setxattr(CHANGE, path, name, content, rng_below(150));
    return ext2_removexattr(CHANGE, path, name);
}

static void look(uint32_t kind, const char *path) {
    char out[200];
    if (kind == 0) {
        uint32_t offset = rng_below(12000);
        fold_file(path, offset, rng_below(20000));
    } else if (kind == 1) fold_stat(path);
    else if (kind == 2) fold_link(path);
    else if (kind == 3) fold_list(directories[rng_below(6)]);
    else if (kind == 4) fold_runs(path);
    else if (kind == 5) fold_attributes(path);
    else if (kind == 6) {
        uint32_t from = rng_below(20000);
        fold_number(ext2_seek_data_hole(ON, path, from, rng_below(2)));
    } else {
        long len = ext2_getxattr(ON, path, attributes[rng_below(4)], out, sizeof out);
        fold_number(len);
        if (len > 0) fold(out, len);
    }
}

static void change_much(int round) {
    uint32_t block_size = 1024 << round % 3;
    shape s = { block_size, 128 << round % 2, round % 4 > 1, 1500, 512, 64 };
    format(s);
    for (int step = 0; step < 400; step++) {
        char path[200], name[40];
        uint32_t kind = rng_below(30);
        make_path(path);
        if (kind < 21) {
            long result = change(kind, path, block_size);
            fold_number(result < 0 ? -1 : result);
        } else look(kind - 21 & 7, path);
        if (step % 20 != 19) continue;
        fold(disk, disk_sectors * 512);
        sprintf(name, "round %d step %d", round, step);
        record_fold(name);
    }
}

/* All groups below 4 GiB are full, so what is written lands above it. */
static void use_the_end(void) {
    shape s = { 4096, 256, 0, 1200000, 32768, 1024, 33 };
    format(s);
    for (int i = 0; i < 40; i++) {
        char path[20];
        sprintf(path, "file%d", i);
        fold_number(ext2_write_path(CHANGE, path, content + i, 1000 * i));
        fold_number(ext2_pwrite_path(CHANGE, path, 5000000, content, 9000));
    }
    fold_number(ext2_unlink_path(CHANGE, "file3"));
    fold_number(ext2_mkdir_path(CHANGE, "directory"));
    for (int i = 0; i < 40; i++) {
        char path[20];
        sprintf(path, "file%d", i);
        fold_runs(path);
        fold_file(path, 0, 50000);
        fold_file(path, 4999000, 50000);
    }
    fold_list("");
    record_fold("above 4 GiB");
}

int main(void) {
    make_content();
    ext2_set_clock(now);
    g_e2_path_cache = 0;
    rng_seed(43);
    for (int round = 0; round < 12; round++) change_much(round);
    use_the_end();
    return 0;
}
