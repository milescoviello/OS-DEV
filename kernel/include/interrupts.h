#pragma once
#include <stdint.h>

struct registers {
    uint64_t r15, r14, r13, r12, r11, r10, r9, r8;
    uint64_t rbp, rdi, rsi, rdx, rcx, rbx, rax;
    uint64_t int_no, err_code;
    uint64_t rip, cs, rflags, rsp, ss;
};

typedef void (*irq_handler_fn)(struct registers *regs);

void     interrupts_init(void);
void     interrupts_enable(void);
void     interrupts_disable(void);

uint64_t irq_count(int line);
void     irq_install_handler(uint8_t line, irq_handler_fn handler);
void     irq_route_ioapic(uint8_t line);
void     irq_route_ioapic_pci(uint8_t line);
int      irq_is_ioapic_routed(uint8_t line);
uint64_t msi_irq_count(uint8_t vector);
void     watchdog_enable(unsigned seconds);
