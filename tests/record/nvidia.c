// fixed: nvgpu.c s/return \*(volatile uint32_t \*)(nv_bar0 + reg);/return card_read(reg);/
// fixed: nvgpu.c s/\*(volatile uint32_t \*)(nv_bar0 + reg) = val;/card_write(reg, val);/
// fixed: nvgpu.c s/\*(volatile uint8_t \*)(nv_bar0 + 0x601000 + port) = v;/card_write(0x601000 + port, v);/
// fixed: nvgpu.c s/return \*(volatile uint8_t \*)(nv_bar0 + 0x601000 + port);/return card_read(0x601000 + port);/
// fixed: nvgpu.c s/\*(volatile uint32_t \*)(nv_bar0 + 0x001700) = \(.*\);/card_write(0x1700, \1);/
// fixed: nvgpu.c s/uint32_t w = \*(volatile uint32_t \*)(nv_bar0 + 0x700000 + i);/uint32_t w = card_read(0x700000 + i);/
// fixed: nvgpu.c s/\*(volatile uint32_t \*)(nv_bar0 + 0x700000 + (a & 0xffff)) = v;/card_write(0x700000 + (a \& 0xffff), v);/
// fixed: nvgpu.c s/return \*(volatile uint32_t \*)(nv_bar0 + 0x700000 + (a & 0xffff));/return card_read(0x700000 + (a \& 0xffff));/
// fixed: nvgpu.c s/volatile uint32_t \*r = (volatile uint32_t \*)(nv_bar0 + probe\[i\]);/uint32_t r = probe[i];/
// fixed: nvgpu.c s/uint32_t save = \*r;/uint32_t save = card_read(r);/
// fixed: nvgpu.c s/^\( *\)\*r = save ^ 0x00000001u;/\1card_write(r, save ^ 1);/
// fixed: nvgpu.c s/uint32_t rb = \*r;/uint32_t rb = card_read(r);/
// fixed: nvgpu.c s/^\( *\)\*r = save;/\1card_write(r, save);/
// fixed: nvgpu.c s/g_nv_b1\[\(.*\)\] = \([0-9]\);/window_write(\1, \2);/
// fixed: nvgpu.c s/g_nv_b1\[\([^]]*\)\]/window_read(\1)/g
// fixed: nvgpu.c s/ b1\[0x10\] = \(.*\);/ window_write(0x10, \1);/
// fixed: nvgpu.c s/ b1\[n \* 0x400\]/ window_read(n * 0x400)/
// fixed: nvgpu.c s/return (volatile uint8_t \*)hhdm(phys);/return space;/
// fixed: nvgpu.c s/^static void nv_mdelay(unsigned ms) {/&\n    waited += ms; return;/
// fixed: nvgpu.c s/^#include "syscall.h".*/struct statx { uint64_t stx_size; };/
// fixed: nvgpu.c s/for (int t = 0; t < 2000000; t++)/for (int t = 0; t <= 2000; t++, nv_mdelay(1))/
// fixed: nvgpu.c /HS ACR %s after/,/return pass;/s/nv_reg_wr(0x1700, saved1700);//
// fixed: nvgpu.c s/uint32_t chk = nv_vram_rd32(NV_MMU_BASE + NV_CH_PUSH);/uint32_t chk = 0;/
#include "record.h"
#include <setjmp.h>
#include <sys/wait.h>
#include <unistd.h>

static volatile uint8_t space[16 << 20];
static uint64_t waited;
uint32_t card_read(uint32_t reg);
void card_write(uint32_t reg, uint32_t value);
uint32_t window_read(uint32_t word);
void window_write(uint32_t word, uint32_t value);
#include <nvgpu.c>
#include <nvdrm.c>

enum { ROM = 0x40000, REGION = 4 << 20, SEC2 = 0x087000, PMU = 0x10A000, TABLES = 0x10000000, FILES = 20 };
enum { WINDOW = 0x1000000, CHECKPOINT = 4096, GEFORCE_1030 = 0x138, GEFORCE_710 = 0x106 };
enum { SECOND_IMAGE = 0x2000, DATA_IMAGE = 0x3000, MOVED = DATA_IMAGE - SECOND_IMAGE };
enum {
    NOTHING, PMU_SCRUB, PMU_DONE, POSTED, MEMORY_SIZE, WINDOW_BUSY, NO_SLOT, NO_ANSWER, IDENTITY, FLUSH, ENGINES, NO_ENGINES, RUNLIST,
    SEMAPHORE, COPIES, SEC2_SCRUB, FUSE, BIND, HALT, MAILBOX, PROTECTED, NO_MESSAGE, WRONG_MESSAGE, SMALL_QUEUE, WRAPS, NO_REPLY,
    LONG_REPLY, BOOTSTRAP, FECS_READY, FECS_ANSWER, IN_DATA_MEMORY, WAYS
};
enum { NOT_ARMED = WAYS, IN_MEMORY, OTHER_CHIP, NO_CHIP, OTHER_ROM, SCRIPTS, SESSIONS = SCRIPTS + 14 };

struct answer { uint32_t writes, where, value; };

static uint32_t memory[3][REGION / 4], known[3][REGION / 4], registers[4 << 20];
static int broken, chip;
static struct answer answers[1 << 16];
static uint32_t answer_count, writes, checkpoint_count, shared_memory[256], shared_at, data_memory[4096], data_at, starts;
static uint16_t checkpoints[1 << 12];
static uint8_t files[FILES][4096];
static uint32_t file_sizes[FILES];

static uint32_t *place(uint32_t (*from)[REGION / 4], uint32_t address) {
    static uint32_t nowhere;
    uint32_t region = (address >> 28) - 1, offset = address & 0x0FFFFFFF;
    nowhere = 0;
    return region > 2 || offset >= REGION ? &nowhere : &from[region][offset / 4];
}

static uint32_t translate(uint32_t address) {
    uint32_t entry = *place(memory, TABLES + 0x5000 + (address >> 12) * 8);
    if (broken == IDENTITY) return TABLES + 0x100000 + address;
    return entry & 1 ? (entry & ~1u) << 4 | (address & 0xFFF) : 0;
}

static void fold_word(uint32_t word) { fold_state = (fold_state ^ word) * 0x100000001B3ull; }

static void note_write(uint32_t where, uint32_t value) {
    fold_word(waited);
    fold_word(where);
    fold_word(value);
    if (++writes % CHECKPOINT == 0) checkpoints[checkpoint_count++] = fold_state;
}

static uint32_t note_read(uint32_t where, uint32_t value) {
    int is_stream = where == SEC2 + 0xAC4 || where == SEC2 + 0x1C4;
    for (uint32_t i = answer_count; !is_stream && i-- > 0 && answers[i].writes == writes;)
        if (answers[i].where == where) {
            if (answers[i].value != value) abort();
            return value;
        }
    answers[answer_count++] = (struct answer){ writes, where, value };
    return value;
}

static void run_method(uint32_t method, uint32_t value) {
    static uint32_t semaphore[4], copy[8], has_copied;
    if (method >= 0x10 && method < 0x20) {
        semaphore[(method - 0x10) / 4] = value;
        if (method == 0x1C && broken != SEMAPHORE) *place(memory, translate(semaphore[1])) = semaphore[2];
    }
    if (method >= 0x400 && method < 0x420) copy[(method - 0x400) / 4] = value;
    if (method == 0x300 && !has_copied++)
        for (uint32_t i = broken == COPIES ? 4 : 0; i < copy[6] * copy[7]; i += 4)
            *place(memory, translate(copy[3] + i)) = *place(memory, translate(copy[1] + i));
}

static void run_channel(uint32_t put) {
    uint32_t entry = TABLES + 0x13000 + (put - 1) * 8;
    uint32_t at = *place(memory, entry), count = *place(memory, entry + 4) >> 10;
    for (uint32_t i = 0; i < count;) {
        uint32_t header = *place(memory, translate(at + 4 * i++)), method = (header & 0xFFF) << 2, more = header >> 16 & 0x1FFF;
        if (header >> 29 == 4) run_method(method, more);
        else for (uint32_t k = 0; k < more; k++) run_method(method + 4 * k, *place(memory, translate(at + 4 * i++)));
    }
    *place(memory, translate(0x11088)) = put;
}

uint32_t window_read(uint32_t word) { return note_read(WINDOW + word * 4, *place(memory, translate(word * 4))); }

void window_write(uint32_t word, uint32_t value) {
    note_write(WINDOW + word * 4, value);
    *place(memory, translate(word * 4)) = value;
    if (word * 4 == 0x1108C) run_channel(value);
}

static uint32_t *message_word(uint32_t at) { return at >> 24 ? &shared_memory[at / 4 % 256] : &data_memory[at / 4 % 4096]; }
static uint32_t messages_at(void) { return broken == IN_DATA_MEMORY ? 0x400 : 0x1000000; }

static void answer_command(uint32_t head) {
    uint32_t at = registers[(SEC2 + 0xA30) / 4], from = head - 16;
    if (broken == NO_REPLY) return;
    if (broken == WRAPS) at = messages_at();
    uint32_t reply[4] = { 0x08 | (broken == LONG_REPLY ? 200 : 16) << 8 | (*message_word(from) & 0xFF000000), 0, broken == BOOTSTRAP ? 7 : 0,
                          *message_word(from + 12) };
    for (int i = 0; i < 4; i++) *message_word(at + 4 * i) = reply[i];
    registers[(SEC2 + 0xA30) / 4] = at + 16;
}

static void start_real_time_system(void) {
    uint32_t base = messages_at();
    uint32_t message[8] = { (broken == WRONG_MESSAGE ? 2 : 1) | 32 << 8, 0x0200, base + 0x80, broken == SMALL_QUEUE ? 0x10 : 0x80, base, 0x80 | 1 << 24 };
    registers[(SEC2 + 0xA34) / 4] = registers[(SEC2 + 0xA30) / 4] = base;
    registers[(SEC2 + 0xA00) / 4] = base + 0x80;
    if (broken == NO_MESSAGE) return;
    for (int i = 0; i < 8; i++) *message_word(base + 4 * i) = message[i];
    registers[(SEC2 + 0xA30) / 4] = base + 32;
    registers[(SEC2 + 8) / 4] |= 0x40;
}

static uint32_t protected_edge(uint32_t which) {
    uint32_t settings = TABLES + 0x40000 + 0x100 + 0x220;
    return broken == PROTECTED ? 0x100 : which == 2 ? *place(memory, settings) : *place(memory, settings + 4) - 0x200;
}

static void start_sec2(void) {
    if (starts++) { start_real_time_system(); return; }
    registers[(SEC2 + 0x100) / 4] = broken == HALT ? 0 : broken % 2 ? 0x50 : 0x10;
    registers[(SEC2 + 0x40) / 4] = broken == MAILBOX ? 0x23 : 0;
}

void card_write(uint32_t reg, uint32_t value) {
    note_write(reg, value);
    if (reg >= 0x700000 && reg < 0x800000) {
        uint32_t address = (registers[0x1700 / 4] << 16) + (reg & 0xFFFFF);
        *place(memory, address) = *place(known, address) = value;
        return;
    }
    registers[reg / 4] = value;
    switch (reg) {
    case PMU + 0x100:
        if (broken != PMU_DONE) registers[0x10A040 / 4] |= 0x2000;
        if (broken != POSTED) registers[0x2240C / 4] |= 2;
        break;
    case 0x70000: registers[reg / 4] = broken == FLUSH ? 2 : 0; break;
    case 0x100CD4: registers[reg / 4] = protected_edge(value); break;
    case SEC2 + 0x54:
        registers[(SEC2 + 8) / 4] |= 8;
        registers[(SEC2 + 0xDC) / 4] = (broken == BIND ? 1 : 5) << 12;
        break;
    case SEC2 + 0x58: registers[(SEC2 + 0xDC) / 4] = (broken == BIND) << 12; break;
    case SEC2 + 0x100: case SEC2 + 0x130: start_sec2(); break;
    case SEC2 + 0xAC0: shared_at = (value & 0xFFFFFF) | 1 << 24; break;
    case SEC2 + 0x1C0: data_at = value & 0xFFFFFF; break;
    case SEC2 + 0xAC4: *message_word(shared_at) = value; shared_at += 4; break;
    case SEC2 + 0x1C4: *message_word(data_at) = value; data_at += 4; break;
    case SEC2 + 0xA00: answer_command(value); break;
    case 0x409100: case 0x409130: registers[0x409800 / 4] = broken != FECS_READY; break;
    case 0x409504: if (value == 0x10 && broken != FECS_ANSWER) registers[0x409800 / 4] = 0x2A000;
    }
}

uint32_t card_read(uint32_t reg) {
    uint32_t value = registers[reg / 4];
    if (reg >= 0x700000 && reg < 0x800000) {
        uint32_t address = (registers[0x1700 / 4] << 16) + (reg & 0xFFFFF);
        value = *place(memory, address);
        return value == *place(known, address) ? value : note_read(reg, value);
    }
    if (reg == SEC2 + 0xAC4) { value = *message_word(shared_at); shared_at += 4; }
    if (reg == SEC2 + 0x1C4) { value = *message_word(data_at); data_at += 4; }
    return note_read(reg, value);
}

static void put8(uint32_t at, uint32_t value) { space[0x300000 + at] = value; }
static void put16(uint32_t at, uint32_t value) { put8(at, value); put8(at + 1, value >> 8); }
static void put(uint32_t at, uint32_t value) { put16(at, value); put16(at + 2, value >> 16); }

static uint32_t script_register(void) {
    static const uint32_t choices[] = { 0x000200, 0x00E100, 0x00E18C, 0x614100, 0x40610000, 0x10F203, 0xF0001000, 0x022400 };
    return choices[rng_below(8)];
}

static uint32_t add_operation(uint32_t at, int is_nested) {
    static const uint8_t kinds[] = {
        0x7A, 0x6E, 0x5F, 0x90, 0x97, 0x75, 0x72, 0x38, 0x56, 0x53, 0x69, 0x4C, 0x58, 0x74, 0x8E, 0xA9, 0x8C, 0x8D, 0x33, 0x5B,
    };
    uint8_t kind = kinds[rng_below(is_nested ? 18 : 20)];
    uint32_t some = rng_below(4);
    put8(at, kind);
    switch (kind) {
    case 0x7A: put(at + 1, script_register()); put(at + 5, rng_next()); return at + 9;
    case 0x90: put(at + 1, script_register()); put(at + 5, script_register()); return at + 9;
    case 0x6E: case 0x97: put(at + 1, script_register()); put(at + 5, rng_next()); put(at + 9, rng_next()); return at + 13;
    case 0x5F:
        put(at + 1, script_register());
        put8(at + 5, some ? rng_below(32) : 0xE1 + rng_below(31));
        put(at + 6, rng_next());
        put(at + 10, rng_next());
        put(at + 14, script_register());
        put(at + 18, rng_next());
        return at + 22;
    case 0x75: put8(at + 1, some); return at + 2;
    case 0x56: put8(at + 1, some); put8(at + 2, rng_below(3)); return at + 3;
    case 0x53: put16(at + 1, rng_next()); return at + 3;
    case 0x69:
        put16(at + 1, some ? 0x3C4 + rng_below(8) : 0x3C3);
        put8(at + 3, rng_next());
        put8(at + 4, some ? rng_next() : 1);
        return at + 5;
    case 0x4C: put8(at + 3, some); return at + 4 + some * 3;
    case 0x58:
        put(at + 1, script_register());
        put8(at + 5, some);
        for (uint32_t i = 0; i < some; i++) put(at + 6 + 4 * i, rng_next());
        return at + 6 + 4 * some;
    case 0x74: put16(at + 1, rng_below(9)); return at + 3;
    case 0xA9: put8(at + 1, some); return at + 2 + some;
    case 0x33:
        put8(at + 1, some);
        at = add_operation(add_operation(at + 2, 1), 1);
        put8(at, 0x36);
        return at + 1;
    case 0x5B: put16(at + 1, 0x900 + 0x100 * rng_below(3)); return at + 3;
    }
    return at + 1;
}

static void add_script(uint32_t at, int operations, int is_nested) {
    while (operations--) at = add_operation(at, is_nested);
    put8(at, 0x71);
}

static void add_image(uint32_t at, uint32_t kind, uint32_t size, int is_last, int has_extension) {
    put16(at, kind == 3 ? 0xBB77 : 0xAA55);
    put8(at + 2, size / 512);
    put16(at + 0x18, 0x60);
    memcpy((void *)(space + 0x300060 + at), kind == 3 ? "RGIS" : "PCIR", 4);
    put16(at + 0x64, 0x10DE);
    put16(at + 0x66, 0x1D01);
    put16(at + 0x6A, 0x18);
    put16(at + 0x70, has_extension ? 1 : size / 512);
    put8(at + 0x74, kind);
    put8(at + 0x75, is_last != has_extension ? 0x80 : 0);
    if (!has_extension) return;
    memcpy((void *)(space + 0x300080 + at), "NPDE", 4);
    put16(at + 0x88, size / 512);
    put8(at + 0x8A, is_last ? 0x80 : 0);
}

static void add_lines(uint32_t version) {
    put16(0x36, 0x700);
    put(0x700, 0x40 | 0x10 << 8);
    put(0x706, 0x4EDCBDCB);
    put16(0x70A, 0x740);
    put(0x740, version | 4 << 8 | 6 << 16 | 5 << 24);
    for (int i = 0; i < 6; i++) {
        put(0x744 + 5 * i, rng_next());
        put8(0x748 + 5 * i, rng_next());
        if (i == 3) put8(0x745 + 5 * i, 0xFF);
    }
}

static void add_loader(uint32_t at) {
    static const uint32_t numbers[] = { 0, 0, 0x100, 0x200, 0x400, 0x10, 0x40, 0x140, 0x100, 0x240, 0x600, 0x80 };
    for (int i = 0; i < 12; i++) put(at + 4 * i, numbers[i]);
    for (int i = 0; i < 0x2C0; i += 4) put(at + 0x30 + i, rng_next());
}

static void make_rom(int session) {
    static const uint8_t letters[] = "IMp2BC";
    int has_extension = session == IN_MEMORY;
    add_image(0, 0, SECOND_IMAGE, 0, has_extension);
    add_image(SECOND_IMAGE, 3, DATA_IMAGE - SECOND_IMAGE, 0, 0);
    add_image(DATA_IMAGE, 0xE0, 0x4000, 1, has_extension);
    memcpy((void *)(space + 0x300200), "\xFF\xB8" "BIT", 5);
    put(0x208, 12 | 6 << 8 | 6 << 16);
    for (int i = 0; i < 6; i++) {
        uint32_t entry = 0x20C + 6 * i;
        put8(entry, letters[i]);
        put8(entry + 1, i == 2 && chip != GEFORCE_710 ? 2 : 1);
        put16(entry + 2, i == 0 ? 0x1C : 8);
        put16(entry + 4, 0x300 + 0x40 * i);
    }
    put16(0x300, 0x400);
    put16(0x306, 0x440);
    put16(0x314, 0x500);
    put16(0x316, 0x40);
    put16(0x318, 0x540);
    put16(0x31A, 0x60);
    put16(0x400, 0x800);
    put16(0x402, 0x900);
    for (int i = 0; i < 4; i++) {
        put(0x440 + 12 * i, script_register());
        put(0x444 + 12 * i, i % 2 ? 0 : 1);
    }
    for (int i = 0; i < 0xA0; i += 4) put(0x500 + i, rng_next());
    put(0x380, 0x2200);
    put(MOVED + 0x2200, 1 | 4 << 8 | 6 << 16 | 2 << 24);
    put8(MOVED + 0x2204, 1);
    put(MOVED + 0x2206, 0x2280);
    put8(MOVED + 0x220A, 4);
    put(MOVED + 0x220C, 0x2300);
    add_loader(MOVED + 0x2300);
    add_lines(session % 3 == 0 ? 0x41 : session % 3 == 1 ? 0x40 : 0x30);
    add_script(0x800, 14, 0);
    for (int i = 0; i < 3; i++) add_script(0x900 + 0x100 * i, 5, 1);
    if (session == SESSIONS - 1) put8(0x800, 0x12);
    if (session == OTHER_ROM) put16(0x66, 0x1D02);
}

static void put_in_file(int file, uint32_t at, uint32_t value) { memcpy(files[file] + at, &value, 4); }

static void make_files(void) {
    static const uint16_t sizes[FILES] = {
        0x240, 0x900, 16, 16, 0x180, 0x2C8, 0x90, 192, 0x180, 0x208, 0x84, 192, 16, 16, 16, 16, 0x9C, 0xC00, 192, 16,
    };
    static const uint32_t loader[] = { 0x10DE, 0, 0, 0x20, 0x40, 0, 0, 0, 0xFD, 0, 0x10, 0x130 };
    static const uint32_t code[] = { 0x10DE, 0, 0, 0x20, 0x100, 0x800, 0, 0, 0x60, 0, 0xA0, 16, 0x50, 0x54, 0xC0, 0, 0, 0, 0, 0, 0x240, 8 };
    static const uint32_t header[] = { 0, 0x80, 0x100, 0x300, 1, 0x80, 0x90 };
    static const uint32_t description[] = { 0x1F0, 0xF1, 0, 0x200, 0x9F0, 0, 0, 0x24, 0, 0x600, 0x700, 0x2B0 };
    for (int file = 0; file < FILES; file++) {
        file_sizes[file] = sizes[file];
        for (uint32_t i = 0; i < sizes[file]; i++) files[file][i] = rng_next();
    }
    for (int file = 4; file <= 8; file += 4) {
        put_in_file(file, 12, 0x20);
        put_in_file(file, 16, 0x40);
        put_in_file(file, 0x20, file == 4 ? 0x7E : 0x34);
        put_in_file(file, 0x2C, 0x120);
    }
    for (int i = 0; i < 12; i++) put_in_file(0, 4 * i, loader[i]);
    for (int i = 0; i < 22; i++) put_in_file(1, 4 * i, code[i]);
    for (int i = 0; i < 7; i++) put_in_file(1, 0xC0 + 4 * i, header[i]);
    for (int i = 0; i < 12; i++) put_in_file(16, 84 + 4 * i, description[i]);
}

static int file_at(const char *path) {
    static const char root[] = "/disk2/lib/firmware/nvidia/gp108/";
    if (memcmp(path, root, strlen(root))) abort();
    for (int i = 0; i < FILES; i++)
        if (!strcmp(path + strlen(root), nv_fw_files[i])) return i;
    abort();
}

int vfs_stat(const char *path, struct statx *out) {
    out->stx_size = file_sizes[file_at(path)];
    return 0;
}
long vfs_read(const char *path, void *out, unsigned long room) {
    int file = file_at(path);
    memcpy(out, files[file], file_sizes[file]);
    return file_sizes[file];
}

static uint32_t settings[64] = { [0] = 0x1D0110DE, [2] = 0x030000A1, [4] = 0xFD000000, [5] = 0xE000000C, [7] = 0xF000000C, [9] = 0xE001, [20] = 1 };
static int is_measured[6];
uint32_t pci_read32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t at) {
    static const uint32_t sizes[6] = { 0xFF000000, 0xF000000C, 0xFFFFFFFF, 0xFE00000C, 0xFFFFFFFF, 0xFFFFFF81 };
    if (bus != 1 || slot || func) return 0xFFFFFFFF;
    int bar = at / 4 - 4;
    return bar >= 0 && bar < 6 && is_measured[bar] ? sizes[bar] : settings[at / 4];
}
void pci_write32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t at, uint32_t value) {
    int bar = at / 4 - 4;
    if (bar >= 0 && bar < 6) is_measured[bar] = value == 0xFFFFFFFF;
    else settings[at / 4] = value;
}

static int has_late_task;
static jmp_buf after_task;
int vmm_map(uint64_t virt, uint64_t phys, uint64_t flags) { return 0; }
uint64_t timer_cycles_per_ms(void) { return 0; }
void *kmalloc(size_t size) { return calloc(size, 1); }
void kfree(void *block) {}
void kprintf(const char *format, ...) {}
void task_sleep_ms(uint64_t ms) { abort(); }
task_t *task_create(void (*entry)(void), uint64_t root, void *program) { has_late_task = 1; return 0; }
void task_exit(void) { longjmp(after_task, 1); }

static void prepare_card(int session) {
    static const uint32_t engines[] = { 0x80000003, 0x80000036 | 12 << 9, 0x00400001, 0, 0x8000004F, 0x80600016 | 6 << 9, 0x00104001 };
    if (session >= SCRIPTS) for (int i = 0; i < 8; i++) registers[(script_register() & 0x1FFFFFFC) % (16 << 20) / 4] = rng_next();
    registers[0] = session == NO_CHIP ? 0 : (uint32_t)chip << 20 | 0xA1;
    registers[0x100CE0 / 4] = broken == MEMORY_SIZE ? 0xBAD00100 : 0x2A;
    registers[0x022438 / 4] = registers[0x02243C / 4] = 2;
    registers[0x022458 / 4] = 1;
    registers[0x11020C / 4] = registers[0x11120C / 4] = 1024;
    registers[0x90020C / 4] = registers[0x90420C / 4] = 4096;
    registers[0x619F04 / 4] = session == IN_MEMORY ? 0x300009 : 0;
    registers[(PMU + 0x10C) / 4] = broken == PMU_SCRUB ? 6 : 0;
    registers[(SEC2 + 0x10C) / 4] = broken == SEC2_SCRUB ? 6 : 0;
    registers[(SEC2 + 0x108) / 4] = 0x80;
    registers[(SEC2 + 0x408) / 4] = broken == FUSE ? 0x100000 : 0;
    registers[0x1710 / 4] = broken == WINDOW_BUSY ? 3 : 0;
    registers[0x100C80 / 4] = (broken == NO_SLOT ? 0 : 0x70000) | (broken == NO_ANSWER ? 0 : 0x8000);
    for (int i = 0; i < (broken == ENGINES ? 3 : 7); i++) registers[0x022700 / 4 + i] = broken == NO_ENGINES ? 0xBAD00200 : engines[i];
    registers[0x2004 / 4] = 3;
    for (int i = 0; i < 3; i++) registers[0x2390 / 4 + i] = 1 << i | (i > 0) << 3;
    registers[(0x2284 + 3 * 8) / 4] = broken == RUNLIST ? 0x100000 : 0;
    registers[0x41A100 / 4] = broken % 2 ? 0x40 : 0;
    if (session != IN_MEMORY) return;
    memcpy(memory[2], (void *)(space + 0x300000), ROM);
    memcpy(known[2], memory[2], ROM);
    put(0x440, 0);
}

static void put_number(uint8_t **at, uint32_t value) {
    for (; value >= 0x80; value >>= 7) *(*at)++ = value | 0x80;
    *(*at)++ = value;
}

static void record_rom(void) {
    static uint8_t out[ROM];
    uint8_t *at = out;
    const uint8_t *rom = (const uint8_t *)space + 0x300000;
    for (uint32_t from = 0, last = 0; from < ROM; last = from) {
        while (from < ROM && !rom[from]) from++;
        uint32_t end = from, zeros = 0;
        while (end < ROM && zeros < 4) zeros = rom[end++] ? 0 : zeros + 1;
        end -= zeros;
        put_number(&at, from - last);
        put_number(&at, end - from);
        memcpy(at, rom + from, end - from);
        at += end - from;
        from = end;
    }
    record("rom", out, at - out);
}

static void record_answers(void) {
    static uint8_t out[1 << 20];
    uint8_t *at = out;
    for (uint32_t i = 0; i < answer_count; i++) {
        put_number(&at, answers[i].writes - (i ? answers[i - 1].writes : 0));
        put_number(&at, answers[i].where);
        put_number(&at, answers[i].value);
    }
    record("answers", out, at - out);
}

int vmm_user_ok(uint64_t address, uint64_t size) { return 1; }

static void record_requests(void) {
    static const uint32_t sizes[] = { 0, 23, 24, 31, 32, 55, 56, 72, 135, 136, 200, 512, 513 };
    static const uint32_t numbers[] = { 0x40, 0x42, 0x47, 0x47, 0x47, 0x47, 0x47, 0x51 };
    rng_seed(0);
    for (int i = 0; i < 2000; i++) {
        static uint8_t data[1024];
        uint32_t size = sizes[rng_below(13)], number = numbers[rng_below(8)], a = rng_below(6), b = rng_below(3), c = rng_below(2);
        for (int k = 0; k < 600; k++) data[k] = rng_next();
        if (number == 0x40) { memset(data, 0, 8); data[0] = i % 20; }
        if (number == 0x47) { data[1] = a; data[25] = b * c; if (c) memcpy(data + 52, "\x80\0\0", 4); }
        fold_number(nvdrm_ioctl(size << 16 | number, data));
        fold(data, 600);
        if (i % 100 == 99) record_fold("requests");
    }
}

static void run_session(int session) {
    broken = session < WAYS ? session : NOTHING;
    chip = session >= SCRIPTS ? GEFORCE_710 : session == OTHER_CHIP ? 0x124 : GEFORCE_1030;
    rng_seed(session < IN_MEMORY ? 0 : session);
    make_rom(session < IN_MEMORY ? 0 : session);
    g_nv_exec = session != NOT_ARMED && session != SESSIONS - 2;
    record("may_write", &g_nv_exec, 1);
    if (session == 0 || session >= IN_MEMORY) record_rom();
    prepare_card(session);
    int result = nvgpu_init();
    uint32_t after[] = { result == 0, nvgpu_drm_ok(), nvgpu_vram_bytes() >> 20, has_late_task, writes, fold_state };
    if (has_late_task && !setjmp(after_task)) nvgpu_late_task();
    record_answers();
    record("checkpoints", checkpoints, 2 * checkpoint_count);
    record("start", after, sizeof after);
    uint32_t end[] = { writes, fold_state };
    record("firmware", end, sizeof end);
    if (session) return;
    fold_state = 0xCBF29CE484222325ull;
    record_requests();
}

int main(void) {
    rng_seed(7);
    make_files();
    for (int i = 0; i < FILES; i++) record("file", files[i], file_sizes[i]);
    for (int session = 0; session < SESSIONS; session++) {
        fflush(stdout);
        if (fork() == 0) {
            run_session(session);
            fflush(stdout);
            _exit(0);
        }
        int status;
        wait(&status);
        if (status) return 1;
    }
    return 0;
}
