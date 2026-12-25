#include "record.h"
#include "iso9660.c"
enum { SECTORS = 40 };
static uint8_t disc[SECTORS * 2048];
static int read_disc(void *context, uint64_t first, uint32_t count, void *out) {
    if (first + count > SECTORS * 4) return -1;
    memcpy(out, disc + first * 512, count * 512);
    return 0;
}
static uint8_t *put(uint8_t *at, const char *name, int len, uint32_t first, uint32_t size, int is_directory) {
    int whole = 33 + len + (len % 2 == 0);
    at[0] = whole;
    memcpy(at + 2, &first, 4);
    memcpy(at + 10, &size, 4);
    at[25] = is_directory ? 2 : 0;
    at[32] = len;
    memcpy(at + 33, name, len);
    return at + whole;
}
static void make(void) {
    memset(disc, 0, sizeof disc);
    uint8_t *volume = disc + 16 * 2048;
    volume[0] = rng_below(4) == 0 ? 0 : 1;
    memcpy(volume + 1, "CD001", 5);
    uint8_t *second = volume + 2048;
    second[0] = rng_below(4) == 0 ? 255 : 1;
    memcpy(second + 1, "CD001", 5);
    put(volume + 156, "\0", 1, 20, 4096, 1);
    put(second + 156, "\0", 1, 20, 4096, 1);
    for (int directory = 20; directory < 26; directory += 2) {
        uint8_t *at = put(put(disc + directory * 2048, "\0", 1, directory, 4096, 1), "\1", 1, 20, 4096, 1);
        static const char *const names[] = { "README.TXT;1", "SUB", "DEEP", "NODOT.;1", "lower.txt", "A.B;12", "LONG_NAME_WITHOUT_END.HTML;1" };
        for (int i = 0; i < 7; i++) {
            int is_directory = i == 1 || i == 2;
            uint32_t first = is_directory ? 20 + 2 * rng_below(4) : 26 + rng_below(16);
            uint32_t size = is_directory ? 4096 : rng_below(9000);
            if (i == 4) at = disc + (directory + 1) * 2048;
            at = put(at, names[i], strlen(names[i]), first, size, is_directory);
        }
    }
    for (int i = 26 * 2048; i < SECTORS * 2048; i++) disc[i] = i * 13 + (i >> 9);
    int damages = rng_below(4);
    for (int i = 0; i < damages; i++) { uint32_t at = 16 * 2048 + rng_below(10 * 2048); disc[at] = (uint8_t)rng_next(); }
}

int main(void) {
    static const char *const paths[] = {
        "", "/", "readme.txt", "/SUB", "sub/readme.txt", "SUB/DEEP/a.b", "nodot", "LOWER.TXT", "long_name_without_end.html", "none", "readme.txt/x", "sub//deep/", "deep/sub/sub/nodot",
    };
    static fatvol_dirent entries[8];
    static uint8_t content[7000];
    rng_seed(9660);
    for (int round = 0; round < 20; round++) {
        for (int i = 0; i < 100; i++) {
            make();
            int is_disc = iso9660_probe(read_disc, 0, 0) == 0;
            fold_number(is_disc);
            for (int p = 0; p < 13 && is_disc; p++) {
                uint32_t size = 0;
                int is_directory = 0;
                int is_found = iso9660_stat_path(read_disc, 0, 0, paths[p], &size, &is_directory) == 0;
                fold_number(is_found ? is_directory : -1);
                fold_number(is_found ? size : 0);
                int n = iso9660_list_path(read_disc, 0, 0, paths[p], entries, 8);
                for (int e = 0; e < n; e++) {
                    fold(entries[e].name, strlen(entries[e].name));
                    fold_number(entries[e].is_dir);
                    fold_number(entries[e].size);
                }
                long len = iso9660_read_path(read_disc, 0, 0, paths[p], content, sizeof content);
                fold_number(len);
                if (len > 0) fold(content, len);
            }
        }
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
