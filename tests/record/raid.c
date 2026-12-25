#include "record.h"
void kprintf(const char *format, ...) { (void)format; }
#include "blockdev.h"
enum { SECTORS = 24 };
static uint8_t disks[4][SECTORS * 512];
int blockdev_count(void) { return 0; }
blockdev_t *blockdev_get(int i) { (void)i; return 0; }
int blockdev_read(int i, uint64_t at, uint32_t count, void *out) {
    if (at >= SECTORS) return -1;
    memcpy(out, disks[i] + at * 512, count * 512);
    return 0;
}
int blockdev_write(int i, uint64_t at, uint32_t count, const void *data) {
    if (at >= SECTORS) return -1;
    memcpy(disks[i] + at * 512, data, count * 512);
    return 0;
}
#include "dm.c"

static dm_mirror_t mirror = { 0, 1 };
static dm_stripe_t stripe = { { 0, 1, 2 }, 3 };
static dm_raid5_t parity = { { 0, 1, 2, 3 }, 4 };
static dm_linear_t linear = { { 0, 1, 2, 3 }, { SECTORS, 10, 20, 24 }, 4 };

static int read_one(int kind, uint64_t at, void *out) {
    return kind == 0 ? dm_mirror_read(&mirror, at, 1, out) : kind == 1 ? dm_stripe_read(&stripe, at, 1, out)
         : kind == 2 ? dm_raid5_read(&parity, at, 1, out) : dm_linear_read(&linear, at, 1, out);
}
static int write_one(int kind, uint64_t at, const void *data) {
    return kind == 0 ? dm_mirror_write(&mirror, at, 1, data) : kind == 1 ? dm_stripe_write(&stripe, at, 1, data)
         : kind == 2 ? dm_raid5_write(&parity, at, 1, data) : dm_linear_write(&linear, at, 1, data);
}

int main(void) {
    static const char *const names[] = { "mirror", "stripe", "parity", "linear" };
    rng_seed(5);
    for (int kind = 0; kind < 4; kind++) {
        memset(disks, 0, sizeof disks);
        for (int step = 0; step < 4000; step++) {
            if (step == 2000) mirror.b_failed = parity.failed[1] = 1;
            uint64_t at = rng_below(90);
            uint8_t data[512] = { 0 };
            if (rng_below(2) == 0) {
                for (int i = 0; i < 512; i++) data[i] = (uint8_t)rng_next();
                fold_number(write_one(kind, at, data) == 0);
            } else {
                int is_read = read_one(kind, at, data) == 0;
                if (!is_read) memset(data, 0, sizeof data);
                fold_number(is_read);
                fold(data, sizeof data);
            }
        }
        for (int i = 0; i < 4; i++) fold(disks[i], sizeof disks[i]);
        record_fold(names[kind]);
        mirror.b_failed = parity.failed[1] = 0;
    }
    return 0;
}
