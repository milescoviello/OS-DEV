#include "record.h"
#include "bpf.c"

void kprintf(const char *format, ...) { (void)format; }

static int below(int limit) { return (int)rng_below((uint32_t)limit); }

int main(void) {
    rng_seed(41);
    for (int round = 0; round < 20; round++) {
        for (int i = 0; i < 500; i++) {
            struct bpf_insn code[20] = { 0 };
            int len = 1 + below(20);
            for (int at = 0; at < len; at++) {
                if (at + 1 == len) code[at].op = BPF_RET;
                else { int limit = below(20) == 0 ? 12 : 10; code[at].op = (uint8_t)(1 + below(limit)); }
                int limit = below(40) == 0 ? 10 : 8;
                code[at].a = (uint8_t)below(limit);
                code[at].b = (uint8_t)below(8);
                code[at].imm = code[at].op == BPF_LDCTX ? below(5) : below(200) - 50;
            }
            int is_valid = bpf_verify(code, len) == 0;
            fold_number(is_valid);
            if (!is_valid) continue;
            for (int run = 0; run < 4; run++) {
                struct bpf_ctx context;
                context.dir = below(2); context.proto = below(18); context.sport = below(100); context.dport = below(100); context.len = below(1500);
                fold_number(bpf_run_prog(code, len, &context));
            }
            static uint8_t native[2048];
            memset(native, 0, sizeof native);
            bpf_jit_compile(code, len, native, sizeof native);
            uint64_t counts = (uint64_t)g_map;
            size_t size = sizeof native;
            while (native[size - 1] == 0) size--;
            for (size_t at = 0; at + 8 <= size; at++) if (!memcmp(native + at, &counts, 8)) memset(native + at, 0, 8);
            fold(native, size);
        }
        for (int at = 0; at < BPF_MAP_N; at++) fold_number((int64_t)g_map[at]);
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
