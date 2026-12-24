#include "record.h"
#define DEFLATE_HOST
#include <inflate.c>
#define state state_deflate
#include <deflate.c>
#include <zip.c>
#include <tar.c>

static uint8_t data[70000], packed[80000], out[80000];

static void fill(size_t n) {
    int kind = rng_below(4);
    for (size_t i = 0; i < n; i++)
        data[i] = kind == 0 ? (uint8_t)rng_next() : kind == 1 ? "the quick brown fox "[rng_below(20)]
                : kind == 2 && i > 40 && rng_below(8) ? data[i - 1 - rng_below(40)] : (uint8_t)(i / 97);
}

static void emit(void *ctx, const char *name, int name_len, const uint8_t *bytes, int len) {
    (void)ctx;
    fold(name, name_len);
    fold(bytes, len);
}

static size_t load(const char *path, uint8_t *to, size_t max) {
    FILE *f = fopen(path, "rb");
    if (!f) { perror(path); exit(1); }
    size_t n = fread(to, 1, max, f);
    fclose(f);
    return n;
}

int main(void) {
    rng_seed(0xDEF1A7E);
    for (int i = 0; i < 300; i++) {
        size_t n = i < 40 ? (size_t)i : rng_below(i < 290 ? 3000 : 70000);
        fill(n);
        int len = gz_deflate(data, n, packed, i % 16 == 15 ? (int)rng_below(400) : (int)sizeof packed);
        fold_number(len);
        if (len > 0) fold(packed, len);
    }
    record_fold("compress");

    for (int i = 0; i < 6000; i++) {
        size_t n = rng_below(600);
        fill(n);
        int len = gz_deflate(data, n, packed, sizeof packed);
        for (int k = rng_below(3); k > 0; k--) { size_t at = rng_below(len); packed[at] = (uint8_t)rng_next(); }
        if (rng_below(8) == 0) len = rng_below(len);
        int got = gz_inflate(packed, len, out, 700);
        fold_number(got);
        if (got > 0) fold(out, got);
        size_t raw = rng_below(200);
        for (size_t k = 0; k < raw; k++) data[k] = (uint8_t)rng_next();
        got = inflate(data, raw, out, 5000);
        fold_number(got);
        if (got > 0) fold(out, got);
    }
    record_fold("decompress");

    static uint8_t zip[20000], tgz[20000], tar[70000], copy[70000];
    size_t zip_len = load("tools/test.zip", zip, sizeof zip), tgz_len = load("tools/test.tgz", tgz, sizeof tgz);
    int tar_len = gz_inflate(tgz, tgz_len, tar, sizeof tar);
    for (int i = 0; i < 4000; i++) {
        memcpy(copy, zip, zip_len);
        for (int k = i ? 1 + rng_below(3) : 0; k > 0; k--) { size_t at = rng_below(zip_len); copy[at] = (uint8_t)rng_next(); }
        fold_number(zip_extract(copy, zip_len, emit, 0, out, 4000));
        memcpy(copy, tar, tar_len);
        for (int k = i ? 1 + rng_below(3) : 0; k > 0; k--) { size_t at = rng_below(tar_len); copy[at] = (uint8_t)('0' + rng_below(9)); }
        fold_number(tar_extract(copy, i % 5 ? tar_len : (int)rng_below(tar_len), emit, 0));
    }
    record_fold("archives");
    return 0;
}
