#pragma once
#include <stdint.h>

#define BPF_MAXINSN 64

enum {
    BPF_LDI = 1,
    BPF_LDCTX,
    BPF_ADD,
    BPF_SUB,
    BPF_AND,
    BPF_OR,
    BPF_JEQ,
    BPF_JNE,
    BPF_RET,
    BPF_MAPINC,
    BPF_OP_MAX
};

#define BPF_MAP_N 256

struct bpf_insn { uint8_t op, a, b, _pad; int32_t imm; };

struct bpf_ctx { uint32_t dir, proto, sport, dport, len; };

void bpf_jit_selftest(void);

