#include "record.h"
#define outb hardware_outb
#define inb hardware_inb
#include "io.h"
#undef outb
#undef inb
static void outb(uint16_t port, uint8_t value) { (void)port; (void)value; }
static uint8_t inb(uint16_t port) { (void)port; return 0x20; }
#include "console.c"
#include "serial.c"

void vga_init(void) {}
void vga_putc(char c) { (void)c; }
void fbcon_putc(char c) { (void)c; }
int task_current_id(void) { return 1; }
void task_yield(void) {}
void task_exit(void) {}
task_t *task_create_stack(void (*entry)(void), uint64_t cr3, void *proc, int size) { return 0; }
void input_push(char c) { (void)c; }
void irq_install_handler(uint8_t irq, irq_handler_fn handler) { (void)irq; (void)handler; }

static const char *const pieces[] = {
    "%d", "%i", "%u", "%x", "%X", "%p", "%s", "%c", "%%", "%ld", "%lu", "%lx", "%zu", "%llx", "%lld", "%08x", "%5d",
    "%05d", "%-4d", "%016lx", "%3lu", "%012ld", "%6s", "%q", " and ", "\n",
};
#define COUNT(list) (sizeof(list) / sizeof((list)[0]))

static int takes_argument(const char *piece) {
    static const char *const without[] = { "%%", "%q", "%-4d" };
    for (size_t i = 0; i < COUNT(without); i++) if (!strcmp(piece, without[i])) return 0;
    return piece[0] == '%';
}

int main(void) {
    static const char *const texts[] = { "", "kernel", "100%d", 0 };
    static char out[4096];
    rng_seed(3);
    for (int round = 0; round < 20; round++) {
        for (int i = 0; i < 500; i++) {
            char text[128];
            size_t len = 0;
            uint64_t arguments[8] = { 0 };
            int used = 0;
            for (int piece = 0; piece < 8; piece++) {
                const char *next = pieces[rng_below(COUNT(pieces))];
                memcpy(text + len, next, strlen(next));
                len += strlen(next);
                if (!takes_argument(next)) continue;
                uint64_t bits = rng_next();
                bits >>= rng_below(64);
                if (rng_below(4) == 0) bits = -bits;
                arguments[used++] = next[strlen(next) - 1] == 's' ? (uint64_t)texts[rng_below(4)] : bits;
            }
            text[len] = 0;
            console_capture_begin(out, sizeof out);
            kprintf(text, arguments[0], arguments[1], arguments[2], arguments[3], arguments[4], arguments[5],
                    arguments[6], arguments[7]);
            fold(out, console_capture_end());
        }
        char name[32];
        snprintf(name, sizeof name, "round %d", round);
        record_fold(name);
    }
    return 0;
}
