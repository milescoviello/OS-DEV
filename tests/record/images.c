#include "record.h"
#include <dirent.h>
#include <font.c>
#include <inflate.c>
#define DEFLATE_HOST
#define state deflate_state
#include <deflate.c>
#undef state
#define rd16 gif_rd16
#define next_byte gif_next_byte
#include <gif.c>
#undef rd16
#undef next_byte
#define rd16 jpeg_rd16
#define next_byte jpeg_next_byte
#include <jpeg.c>
#undef rd16
#undef next_byte
#include <png.c>
#include <png_encode.c>
#undef CH
#include <bmp.c>
#include <webp.c>
#undef CH
#include <svg.c>

static uint8_t pixels[4 << 20], scratch[32 << 20];
static uint8_t file[200000], copy[200000], frames[64 * 48 * 4 * 8];

static void clear_tables(void) {
    memset(lzw_prefix, 0, sizeof lzw_prefix);
    memset(lzw_suffix, 0, sizeof lzw_suffix);
}

static int decode_any(const uint8_t *data, int len, int *w, int *h) {
    int across = data[6] | data[7] << 8, down = data[8] | data[9] << 8, screen = across * down;
    switch (data[0] << 8 | data[1]) {
    case 'R' << 8 | 'I': return webp_decode(data, len, pixels, sizeof pixels, scratch, sizeof scratch, w, h);
    case 0xFFD8: return data[2] == 0xFF ? jpeg_decode(data, len, pixels, sizeof pixels, scratch, sizeof scratch, w, h) : -1;
    case 'B' << 8 | 'M': return bmp_decode(data, len, pixels, sizeof pixels, w, h);
    case 0x8950: return png_decode(data, len, pixels, sizeof pixels, scratch, sizeof scratch, w, h);
    case '<' << 8 | 's': return svg_decode(data, len, pixels, 512 * 512 * 4, scratch, sizeof scratch, w, h);
    case 'G' << 8 | 'I':
        if (across > 2048 || down > 2048 || screen > 1 << 20) return -1;
        return gif_decode(data, len, pixels, screen * 4, scratch, screen, w, h);
    }
    return -1;
}

static int picture(const uint8_t *data, int len) {
    int w = 0, h = 0, delays[8];
    clear_tables();
    int ok = decode_any(data, len, &w, &h) == 0 && w <= 2048 && h <= 2048;
    fold_number(ok ? w : -1);
    if (ok) fold(pixels, (size_t)w * h * 4);
    if (data[0] != 'G') return ok ? w : 0;
    clear_tables();
    int n = gif_decode_anim(data, len, frames, sizeof frames, scratch, sizeof scratch, &w, &h, delays, 8);
    fold_number(n);
    for (int i = 0; i < n; i++) fold_number(delays[i]);
    if (n > 0) fold(frames, (size_t)w * h * 4 * n);
    return n;
}

static uint8_t damage(void) {
    static const char markup[] = "0123456789.-+eE%,() \"'<>/=#;:MLHVCSQTAZmlhvcsqtaz";
    return file[0] == '<' ? markup[rng_below(sizeof markup - 1)] : (uint8_t)rng_next();
}

static int by_name(const void *a, const void *b) { return strcmp(a, b); }

int main(void) {
    static char names[64][256];
    char path[300];
    int count = 0;
    DIR *dir = opendir("tests/recorded/pictures");
    for (struct dirent *e; (e = readdir(dir));) if (e->d_name[0] != '.') memcpy(names[count++], e->d_name, 256);
    closedir(dir);
    qsort(names, count, sizeof *names, by_name);
    rng_seed(0x1A6E5);
    for (int i = 0; i < count; i++) {
        snprintf(path, sizeof path, "tests/recorded/pictures/%s", names[i]);
        FILE *f = fopen(path, "rb");
        int len = fread(file, 1, sizeof file, f);
        fclose(f);
        if (picture(file, len) <= 0) fprintf(stderr, "%s: the C does not decode it\n", names[i]);
        record_fold(names[i]);
        for (int k = 0; k < 400; k++) {
            memcpy(copy, file, len);
            for (int changes = 1 + rng_below(3); changes > 0; changes--) { size_t at = rng_below(k % 2 ? len : 200 < len ? 200 : len); copy[at] = damage(); }
            picture(copy, k % 8 ? len : 60 + (int)rng_below(len - 60));
        }
        record_fold("damaged");
    }

    for (int i = 0; i < 200; i++) {
        int w = 1 + rng_below(60), h = 1 + rng_below(60), noise = rng_below(3);
        for (int k = 0; k < w * h * 3; k++) file[k] = rng_below(8) < noise ? (uint8_t)rng_next() : (uint8_t)(k / 7);
        int room = i % 8 ? (int)sizeof copy : (int)rng_below(6000);
        int len = png_encode(file, w, h, copy, room, scratch, sizeof scratch);
        fold_number(len);
        if (len > 0) fold(copy, len);
    }
    record_fold("written");
    return 0;
}
