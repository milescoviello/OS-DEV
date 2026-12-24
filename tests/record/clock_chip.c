#include "record.h"
#define outb hardware_outb
#define inb hardware_inb
#include "io.h"
#undef outb
#undef inb
static uint8_t registers[128], selected;
static void outb(uint16_t port, uint8_t value) { if (port == 0x70) selected = value; else registers[selected] = value; }
static uint8_t inb(uint16_t port) { (void)port; return registers[selected]; }
#include "rtc.c"

void task_yield(void) {}
void task_exit(void) {}
task_t *task_create_stack(void (*entry)(void), uint64_t cr3, void *proc, int size) { return 0; }
void kprintf(const char *format, ...) { (void)format; }

int main(void) {
    static const uint8_t fields[] = { 0, 2, 4, 7, 8, 9 };
    static const uint8_t statuses[] = { 0, 2, 4, 6 };
    rng_seed(5);
    for (int i = 0; i < 4; i++) {
        for (int round = 0; round < 2000; round++) {
            for (int field = 0; field < 6; field++) registers[fields[field]] = (uint8_t)rng_next();
            registers[0x0B] = statuses[i];
            struct rtc_time time;
            rtc_now(&time);
            const int numbers[] = { time.year, time.month, time.day, time.hour, time.min, time.sec };
            for (int at = 0; at < 6; at++) fold_number(numbers[at]);
            fold_number(rtc_unix());
            struct rtc_time set;
            set.year = 2000 + rng_below(100);
            set.month = 1 + rng_below(12);
            set.day = 1 + rng_below(31);
            set.hour = rng_below(24);
            set.min = rng_below(60);
            set.sec = rng_below(60);
            rtc_set(&set);
            uint8_t written[6];
            for (int field = 0; field < 6; field++) written[field] = registers[fields[field]];
            fold(written, sizeof written);
            registers[0x0B] = 6;
            for (int field = 0; field < 6; field++) registers[fields[field]] = (uint8_t[]){ set.sec, set.min, set.hour, set.day, set.month, set.year % 100 }[field];
            fold_number(rtc_unix());
        }
        char name[32];
        snprintf(name, sizeof name, "status %d", statuses[i]);
        record_fold(name);
    }
    return 0;
}
