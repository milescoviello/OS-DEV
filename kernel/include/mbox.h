#pragma once

long mbox_write(const char *name, const void *data, unsigned long len);
long mbox_read(const char *name, void *buf, unsigned long max);
int  mbox_format(char *buf, int max);
int  mbox_ready(const char *name);
