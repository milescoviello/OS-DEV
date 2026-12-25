#include "record.h"
#include <sys/mman.h>
#define outb hardware_outb
#include "io.h"
#undef outb
static void outb(uint16_t port, uint8_t value) { (void)port; (void)value; }
#include "vga.c"

int main(void) {
    void *screen = (void *)0xB8000;
    if (mmap(screen, 8192, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0) != screen) {
        perror("the text screen's address"); return 1;
    }
    vga_init();
    rng_seed(7);
    for (int round = 0; round < 40; round++) {
        uint8_t colours = (uint8_t)rng_next();
        vga_set_color(colours & 15, colours >> 4);
        for (int i = 0; i < 500; i++) {
            int is_control = rng_below(4) == 0;
            vga_putc(is_control ? "\n\r\t\b"[rng_below(4)] : (char)rng_next());
        }
        for (int cell = 0; cell < VGA_COLS * VGA_ROWS; cell++) fold_number(VGA_MEM[cell]);
        fold_number(cursor_row * VGA_COLS + cursor_col);
        char name[32];
        snprintf(name, sizeof name, "screen %d", round);
        record_fold(name);
    }
    return 0;
}
