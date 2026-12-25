#pragma once

long fanfs_read(const char *name, void *buf, unsigned long max);
long fanfs_serve(void);
long fanfs_wait(char *namebuf, int max);
long fanfs_provide(const void *content, unsigned long len);
