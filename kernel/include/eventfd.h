#pragma once
#include <stdint.h>

long timer_read(const char *ms, void *buf, unsigned long max);
long eventfd_write(const char *name, const void *data, unsigned long len);
long eventfd_read(const char *name, void *buf, unsigned long max);
int  eventfd_format(char *out, int max);
int  eventfd_ready(const char *name);
