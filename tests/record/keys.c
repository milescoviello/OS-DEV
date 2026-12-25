#include "record.h"
#include "interrupts.h"
#include "hid.h"
void kprintf(const char *format, ...) { (void)format; }
#include "keyboard.c"

int main(void) {
    static const uint8_t modifiers[] = { SC_LSHIFT, SC_RSHIFT, SC_LCTRL }, releases[] = { 0, SC_RELEASE };
    rng_seed(35);
    for (int round = 0; round < 20; round++) {
        for (int i = 0; i < 2000; i++) {
            uint32_t kind = rng_below(8);
            if (kind == 0) next_byte = 0xE0;
            else if (kind == 1) { next_byte = modifiers[rng_below(3)]; next_byte |= releases[rng_below(2)]; }
            else if (kind <= 4) next_byte = (uint8_t)rng_below(0x60);
            else next_byte = (uint8_t)rng_next();
            keyboard_handler(0);
            fold_number(input_pop_raw());
            fold_number(input_trygetchar());
        }
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
