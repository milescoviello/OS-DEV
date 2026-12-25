#pragma once
#include <stdint.h>

#define IO_RING_N 16

enum {
    IO_NOP = 0,
    IO_READFILE,
    IO_WRITEFILE,
    IO_PING,
    IO_SLEEP,
    IO_GETRANDOM,
    IO_READ,
    IO_WRITE,
    IO_OPMAX
};

#define IOSQE_IO_LINK (1u << 0)

struct io_sqe {
    uint32_t op;
    uint32_t flags;
    uint64_t a, b, c;
    uint64_t user_data;
};

struct io_cqe {
    uint64_t user_data;
    int64_t  res;
};

struct io_ring {
    volatile uint32_t sq_head, sq_tail;
    volatile uint32_t cq_head, cq_tail;
    uint32_t _resv[4];
    struct io_sqe sqe[IO_RING_N];
    struct io_cqe cqe[IO_RING_N];
};

long io_uring_enter(uint64_t ring_uptr);
