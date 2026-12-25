#define inb hardware_inb
#define outb hardware_outb
#include "io.h"
#undef inb
#undef outb
static uint8_t next_byte;
static uint8_t inb(uint16_t port) { return port == 0x60 ? next_byte : 0x20; }
static void outb(uint16_t port, uint8_t value) { (void)port; (void)value; }
void irq_install_handler(uint8_t line, irq_handler_fn handler) { (void)line; (void)handler; }
