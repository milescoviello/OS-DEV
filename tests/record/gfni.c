#include "record.h"
#define __asm__ if (0) __asm__
#include "vexemu.c"
#undef __asm__

static uint8_t state[832], code[12];
static int is_reading;

void fpu_xsave_to(void *area) { memcpy(area, state, sizeof state); }
void fpu_xrstor_from(const void *area) { memcpy(state, area, sizeof state); }
uint32_t fpu_xsave_size(void) { return sizeof state; }
uint32_t fpu_avx_offset(void) { return 576; }
uint64_t fpu_xcr0(void) { return 7; }
int smp_current_cpu(void) { return 0; }
void kprintf(const char *format, ...) { (void)format; }
int vmm_user_ok(uint64_t start, uint64_t len) {
    if (start >= (uint64_t)code && start + len <= (uint64_t)code + sizeof code) return 1;
    fold_number((int64_t)(start - is_reading * ((uint64_t)code - 0x1000)));
    return 0;
}

int main(void) {
    rng_seed(11);
    for (int round = 0; round < 16; round++) {
        for (int i = 0; i < 500; i++) {
            struct registers r = { 0 };
            uint64_t *const fields[] = { &r.rax, &r.rcx, &r.rdx, &r.rbx, &r.rsp, &r.rbp, &r.rsi, &r.rdi,
                                         &r.r8, &r.r9, &r.r10, &r.r11, &r.r12, &r.r13, &r.r14, &r.r15 };
            for (int field = 0; field < 16; field++) *fields[field] = rng_next();
            r.rip = (uint64_t)code;
            for (size_t at = 0; at < sizeof code; at++) code[at] = (uint8_t)rng_next();
            code[0] = 0xC4;
            code[1] = (code[1] & 0xE0) | 3;
            code[2] = (code[2] & 0x7C) | 0x81;
            code[3] = 0xCE;
            for (size_t at = 0; at < sizeof state; at++) state[at] = (uint8_t)rng_next();
            is_reading = (code[4] & 0xC7) == 5;
            if (vexemu_try(&r)) {
                fold_number((int64_t)(r.rip - (uint64_t)code));
                fold(state, sizeof state);
            }
        }
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
