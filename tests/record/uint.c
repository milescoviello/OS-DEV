#include "record.h"
#include <bignum.c>

static void fill(uint8_t *p, size_t n) { for (size_t i = 0; i < n; i++) p[i] = (uint8_t)rng_next(); }

int main(void) {
    rng_seed(0xB16);
    for (int i = 0; i < 300; i++) {
        size_t len = 4 + rng_below(i < 250 ? 60 : 500);
        uint8_t m[600], a[600], b[600], e[4], out[600];
        fill(m, len); fill(a, len); fill(b, len); fill(e, 4);
        m[0] |= 0x80; m[len - 1] |= 1; a[0] &= 0x7F; b[0] &= 0x7F;
        bignum M_, A_, B_, E_, R_;
        bn_from_bytes(&M_, m, len); bn_from_bytes(&A_, a, len); bn_from_bytes(&B_, b, len); bn_from_bytes(&E_, e, 4);
        bn_modmul(&R_, &A_, &B_, &M_); bn_to_bytes(&R_, out, len); fold(out, len);
        bn_modadd(&R_, &A_, &B_, &M_); bn_to_bytes(&R_, out, len); fold(out, len);
        bn_modsub(&R_, &A_, &B_, &M_); bn_to_bytes(&R_, out, len); fold(out, len);
        bn_modexp(&R_, &A_, &E_, &M_); bn_to_bytes(&R_, out, len); fold(out, len);
    }
    record_fold("numbers");
    return 0;
}

