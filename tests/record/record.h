#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static uint64_t rng_state;
static void rng_seed(uint64_t seed) { rng_state = seed; }
static uint64_t rng_next(void) {
    uint64_t z = (rng_state += 0x9E3779B97F4A7C15ull);
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
    return z ^ (z >> 31);
}
static uint32_t rng_below(uint32_t n) { return (uint32_t)(rng_next() % n); }

static uint64_t fold_state = 0xCBF29CE484222325ull;
static void fold_byte(uint8_t b) { fold_state = (fold_state ^ b) * 0x100000001B3ull; }
static void fold(const void *p, size_t n) {
    for (int i = 0; i < 8; i++) fold_byte((uint8_t)((uint64_t)n >> (8 * i)));
    for (size_t i = 0; i < n; i++) fold_byte(((const uint8_t *)p)[i]);
}
static void fold_number(int64_t v) { fold(&v, sizeof v); }

static void record(const char *name, const void *p, size_t n) {
    printf("%s\t", name);
    for (size_t i = 0; i < n; i++) printf("%02x", ((const uint8_t *)p)[i]);
    printf("\n");
}
static void record_fold(const char *name) {
    record(name, &fold_state, sizeof fold_state);
    fold_state = 0xCBF29CE484222325ull;
}
