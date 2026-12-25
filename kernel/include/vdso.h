#pragma once
#include <stdint.h>

#define VDSO_ADDR  0x80000000ull

struct vdso_time {
    volatile uint32_t seq;
    uint32_t          hz;
    uint64_t          ticks;
    uint64_t          mono_ns;
    uint64_t          real_sec;
    uint32_t          real_nsec;
    uint32_t          _pad;
};

void     vdso_init(void);
void     vdso_tick(uint64_t ticks);
void     vdso_map(uint64_t cr3);
void     vdso_set_realtime(uint64_t unix_sec);
