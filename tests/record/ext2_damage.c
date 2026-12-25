#include "ext2_image.h"

static void look_everywhere(int image) {
    char name[40];
    for (int i = 0; i < 4; i++) {
        static const char *const paths[] = { "a", "sub/b.txt", "/sub/deep/c", "link/e1" };
        fold_file(paths[i], 0, 40000);
        sprintf(name, "image %d file %d", image, i);
        record_fold(name);
        fold_stat(paths[i]);
        sprintf(name, "image %d stat %d", image, i);
        record_fold(name);
    }
    fold_list("sub");
    sprintf(name, "image %d list", image);
    record_fold(name);
    fold_runs("a");
    sprintf(name, "image %d runs", image);
    record_fold(name);
}

int main(void) {
    make_content();
    ext2_set_clock(now);
    g_e2_path_cache = 0;
    rng_seed(44);
    for (int image = 0; image < 150; image++) {
        shape s = { 1024 << image % 3, 256, image % 2, 600, 256, 32 };
        format(s);
        ext2_mkdir_path(CHANGE, "sub");
        ext2_mkdir_path(CHANGE, "sub/deep");
        ext2_symlink_path(CHANGE, "link", "sub/deep");
        ext2_write_path(CHANGE, "a", content, 9000);
        ext2_write_path(CHANGE, "sub/b.txt", content, 3000);
        ext2_pwrite_path(CHANGE, "sub/b.txt", 20000, content, 3000);
        ext2_write_path(CHANGE, "sub/deep/c", content, 5);
        ext2_write_path(CHANGE, "sub/deep/e1", content, 2000);
        uint32_t flips = 1 + rng_below(30);
        for (uint32_t i = 0; i < flips; i++) {
            uint32_t areas[] = { 1024 + rng_below(100), s.block_size * 2 + rng_below(96), rng_below(s.block_size * 40) };
            uint32_t at = areas[i % 3];
            if (i % 3 == 0 && rng_below(4)) continue;
            disk[at] ^= 1 << rng_below(8);
        }
        look_everywhere(image);
    }
    return 0;
}
