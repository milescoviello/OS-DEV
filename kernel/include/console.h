#pragma once

void console_init(void);
void console_write(const char *s);
void console_write_n(const char *s, unsigned long n);
void console_enable_gfx(void);
void console_gfx_release(void);
void console_gfx_reclaim(void);

void kprintf(const char *fmt, ...) __attribute__((format(printf, 1, 2)));

void console_selftest(void);
void console_panic_mode(void);
int  console_in_panic(void);
unsigned console_panic_lock_attempts(void);
void console_panic_selftest(void);
