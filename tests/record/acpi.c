#include "record.h"
#include "acpi_aml.c"

void kprintf(const char *format, ...) { (void)format; }

static uint8_t code[8192];
static uint32_t len;
static void put(int byte) { code[len++] = (uint8_t)byte; }
static void put_number(uint64_t value, int bytes) { for (int i = 0; i < bytes; i++) put(value >> (8 * i)); }
static void put_name(void) {
    static const char *const names[] = { "ABCD", "_SB_", "PCI0", "_S5_", "X___", "SUMN", "FACT", "_CRS" };
    if (rng_below(8) == 0) put("\\^"[rng_below(2)]);
    int parts = rng_below(6) ? 1 : 2 + rng_below(2);
    if (parts == 2) put(0x2E);
    if (parts == 3) { put(0x2F); put(3); }
    for (int i = 0; i < parts; i++) for (int at = 0; at < 4; at++) put(names[rng_below(8)][at]);
}
static void put_part(int first, int second, void (*body)(int), int depth) {
    uint32_t start = len;
    put(first);
    if (second) put(second);
    uint32_t size_at = len;
    put(0); put(0);
    body(depth);
    uint32_t size = len - size_at;
    code[size_at] = 0x40 | (size & 15);
    code[size_at + 1] = (uint8_t)(size >> 4);
    if (size >= 4096) len = start;
}

static void put_data(int depth) {
    switch (rng_below(9)) {
    case 0: put(0x00); break;
    case 1: put(0x01); break;
    case 2: put(0xFF); break;
    case 3: put(0x0A); put_number(rng_next(), 1); break;
    case 4: put(0x0B); put_number(rng_next(), 2); break;
    case 5: put(0x0C); put_number(rng_next(), 4); break;
    case 6: put(0x0E); put_number(rng_next(), 8); break;
    case 7: put(0x0D); for (int i = rng_below(6); i > 0; i--) put('a' + rng_below(26)); put(0); break;
    default: put(0x12); put(8); put(2); put(0x0A); put_number(rng_next(), 1); put(0x0B); put_number(rng_next(), 2); break;
    }
}
static void put_list(int depth);
static void put_named_list(int depth) { put_name(); put_list(depth + 1); }
static void put_method(int depth) { put_name(); put(rng_below(8)); put(0xA4); put(0x01); }
static void put_named(int depth) { put_name(); put_number(rng_next(), 1 + rng_below(6)); }
static void put_fields(int depth) {
    put_name(); put(0);
    for (int i = rng_below(6); i > 0; i--) {
        int kind = rng_below(6);
        if (kind == 0) { put(0); put(rng_below(64)); }
        else if (kind == 1) { put(1); put_number(rng_next(), 2); }
        else { for (int at = 0; at < 4; at++) put("_ABCD"[rng_below(5)]); put(rng_below(64)); }
    }
}
static void put_list(int depth) {
    for (int i = 1 + rng_below(depth > 4 ? 1 : 5); i > 0; i--) {
        switch (rng_below(depth > 4 ? 7 : 11)) {
        case 0: put(0x08); put_name(); put_data(depth); break;
        case 1: put(0x06); put_name(); put_name(); break;
        case 2: put_part(0x14, 0, put_method, depth); break;
        case 3: put(0x5B); put(0x80); put_name(); put(rng_below(3)); put_data(depth); put_data(depth); break;
        case 4: put_part(0x5B, 0x81, put_fields, depth); break;
        case 5: put(0x5B); put(rng_below(2) ? 1 : 2); int is_mutex = code[len - 1] == 1; put_name(); if (is_mutex) put(0); break;
        case 6: put_part(0x5B, 0x83 + rng_below(3), put_named, depth); break;
        case 7: case 8: put_part(0x5B, 0x82, put_named_list, depth); break;
        default: put_part(0x10, 0, put_named_list, depth); break;
        }
    }
}

static void put_value(int depth) {
    static const uint8_t twos[] = { 0x72, 0x74, 0x77, 0x79, 0x7A, 0x7B, 0x7C, 0x7D, 0x7E, 0x7F };
    switch (rng_below(depth > 3 ? 6 : 13)) {
    case 0: put(0x00); break;
    case 1: put(0x01); break;
    case 2: put(0x0A); put_number(rng_next(), 1); break;
    case 3: put(0x0E); put_number(rng_next(), 8); break;
    case 4: put(0x60 + rng_below(8)); break;
    case 5: put(0x68 + rng_below(7)); break;
    case 6: case 7: put(twos[rng_below(sizeof twos)]); put_value(depth + 1); put_value(depth + 1); put(rng_below(2) ? 0 : 0x60 + rng_below(6)); break;
    case 8: put(0x78); put_value(depth + 1); put_value(depth + 1); put(0x60 + rng_below(6)); put(0); break;
    case 9: put(0x80); put_value(depth + 1); put(0); break;
    case 10: put(0x92); put_value(depth + 1); break;
    case 11: put(0x90 + "\0\1\3\4\5"[rng_below(5)]); put_value(depth + 1); put_value(depth + 1); break;
    default: for (int at = 0; at < 4; at++) put("SUMNVAL0"[4 * (depth & 1) + at]); if (!(depth & 1)) { put(0x0A); put(rng_below(9)); } break;
    }
}
static void put_statements(int depth);
static void put_if(int depth) { put_value(1); put_statements(depth + 1); }
static void put_loop(int depth) { put(0x94); put(0x66 + (depth & 1)); put(0x00); put(0x76); put(0x66 + (depth & 1)); put_statements(depth + 1); }
static void put_statements(int depth) {
    for (int i = 1 + rng_below(4); i > 0; i--) {
        switch (rng_below(depth > 2 ? 4 : 9)) {
        case 0: put(0x70); put_value(0); put(0x60 + rng_below(6)); break;
        case 1: put(rng_below(2) ? 0x75 : 0x76); put(0x60 + rng_below(6)); break;
        case 2: put(0x70); put_value(0); for (int at = 0; at < 4; at++) put("VAL0"[at]); break;
        case 3: put(0xA3); break;
        case 4: case 5: put_part(0xA0, 0, put_if, depth); if (rng_below(2)) put_part(0xA1, 0, put_statements, depth + 1); break;
        case 6: put(0x70); put(0x0A); put(rng_below(6)); put(0x66 + (depth & 1)); put_part(0xA2, 0, put_loop, depth); break;
        case 7: if (depth > 0) put(rng_below(2) ? 0xA5 : 0x9F); break;
        default: if (rng_below(3) == 0) { put(0xA4); put_value(0); } break;
        }
    }
}

static void record_objects(void) {
    static uint8_t objects[5 * AML_MAX];
    int count = aml_count(0);
    for (int i = 0; i < count; i++) {
        char name[5];
        objects[5 * i] = (uint8_t)aml_obj(i, name);
        memcpy(objects + 5 * i + 1, name, 4);
    }
    record("definitions", code, len);
    record("objects", objects, 5 * count);
    int64_t sleep = aml_eval_s5();
    record("sleep", &sleep, sizeof sleep);
}

int main(void) {
    rng_seed(29);
    for (int round = 0; round < 30; round++) {
        memset(code, 0, sizeof code);
        len = 36;
        put_list(0);
        aml_parse(code, len);
        record_objects();
        for (int i = 0; i < 5; i++) {
            uint32_t at = 36 + rng_below(len - 36);
            uint8_t before = code[at];
            code[at] = (uint8_t)rng_next();
            aml_parse(code, len);
            record_objects();
            code[at] = before;
        }
    }
    aml_parse(0, 0);
    aml_eval_selftest();
    for (int round = 0; round < 250; round++) {
        memset(code, 0, sizeof code);
        len = 0;
        put_statements(0);
        put(0xA4);
        put_value(0);
        g_emethod_n = 2;
        aml_eval_register("TEST", code, len, 3);
        const uint64_t arguments[] = { 3, rng_next(), rng_below(9) };
        int64_t value = aml_eval_call("TEST", arguments, 3);
        record("method", code, len);
        record("arguments", arguments, sizeof arguments);
        record("value", &value, sizeof value);
    }
    return 0;
}
