#include "record.h"
#include "usb.h"
static uint8_t next_report[8];
void kprintf(const char *format, ...) { (void)format; }
void timer_wait(uint64_t ticks) { (void)ticks; }
int usb_control_xfer(uint8_t a, uint16_t b, const uint8_t c[8], void *d, int e, int f) { return -1; }
int usb_uhci_init(void) { return -1; }
int usb_uhci_port_count(void) { return 0; }
int usb_uhci_port_claimed(int port) { return 1; }
int usb_uhci_enable_port(int port) { return 0; }
void usb_uhci_claim_port(int port) {}
uint8_t usb_alloc_address(void) { return 1; }
int usb_interrupt_xfer(uint8_t a, uint8_t b, uint16_t c, int *toggle, void *out, int len, int *actual) {
    memcpy(out, next_report, 8);
    *actual = 8;
    return 0;
}
static uint16_t events[64];
static uint8_t characters[64];
static int event_count, character_count;
void input_push_raw(unsigned short event) { events[event_count++] = event; }
void input_push(char character) { characters[character_count++] = character; }
#include "usb_kbd.c"

int main(void) {
    static const uint8_t held[] = { 0x2B, 0x4F, 0x50, 0x51, 0x52, 0x1E, 0x1F };
    kb.present = 1;
    rng_seed(38);
    for (int round = 0; round < 20; round++) {
        for (int i = 0; i < 1000; i++) {
            memset(next_report, 0, 8);
            next_report[0] = rng_below(3) == 0 ? (uint8_t)rng_next() : 0;
            for (int place = 2; place < 8; place++) {
                uint32_t kind = rng_below(4);
                next_report[place] = kind == 0 ? rng_below(0x70) : kind == 1 ? held[rng_below(7)] : 0;
            }
            event_count = character_count = 0;
            usb_kbd_poll();
            for (int e = 0; e < event_count; e++) fold_number(events[e]);
            fold_number(-1);
            fold(characters, character_count);
        }
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
