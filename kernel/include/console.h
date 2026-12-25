#pragma once

void console_init(void);
void console_enable_gfx(void);

void kprintf(const char *fmt, ...) __attribute__((format(printf, 1, 2)));

void console_selftest(void);
void console_panic_selftest(void);
