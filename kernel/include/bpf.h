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

long bpf_load(const void *prog, unsigned long bytes);
int  bpf_loaded(void);
long bpf_run(const struct bpf_ctx *ctx);
long bpf_run_prog(const struct bpf_insn *prog, int n, const struct bpf_ctx *ctx);
int  bpf_verify(const struct bpf_insn *in, int n);
void bpf_jit_selftest(void);
int  bpf_format(char *out, int max);

long bpf_trace_load(const void *prog, unsigned long bytes);
int  bpf_trace_loaded(void);
long bpf_trace_run(const struct bpf_ctx *ctx);
uint64_t bpf_map_get(unsigned idx);
int  syscall_histogram_format(char *out, int max);
