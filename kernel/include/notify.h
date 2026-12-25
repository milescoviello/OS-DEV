#pragma once
#include <stdint.h>

long notify_signal(const char *name, const void *data, unsigned long len);

long notify_wait(const char *name, void *buf, unsigned long max);

int  notify_format(char *out, int max);
int  notify_ready(const char *name);
