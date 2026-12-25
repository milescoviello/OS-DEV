#include "record.h"
#include "interrupts.h"
#include "hid.h"
int fb_width(void) { return 640; }
int fb_height(void) { return 480; }
uint32_t fb_get_pixel(int x, int y) { (void)x; (void)y; return 0; }
void fb_pixel(int x, int y, uint32_t colour) { fold_number(x); fold_number(y); fold_number(colour); }
void pic_unmask(uint8_t line) { (void)line; }
void irq_route_ioapic(uint8_t line) { (void)line; }
#define __asm__ if (0) __asm__
#include "mouse.c"
#undef __asm__

int main(void) {
    rng_seed(12);
    for (int has_wheel = 0; has_wheel < 2; has_wheel++) {
        wheel_mode = has_wheel;
        mx = my = buttons = phase = 0;
        rel_dx = rel_dy = wheel_accum = 0;
        for (int i = 0; i < 20000; i++) {
            uint32_t kind = rng_below(40);
            if (kind == 0) {
                int x = (int)rng_below(900) - 100;
                int y = (int)rng_below(700) - 100;
                mouse_set_abs(x, y, buttons);
            } else if (kind == 1) {
                int right, up;
                mouse_read_rel(&right, &up);
                fold_number(right);
                fold_number(up);
                fold_number(mouse_read_wheel());
            } else {
                next_byte = (uint8_t)rng_next();
                mouse_handler(0);
            }
            fold_number(mx);
            fold_number(my);
            fold_number(buttons);
        }
        record_fold(has_wheel ? "with a wheel" : "without a wheel");
    }
    mouse_paint_at(0, 0);
    record_fold("arrow");
    return 0;
}
