#pragma once

long fanfs_serve(void);
long fanfs_wait(char *namebuf, int max);
long fanfs_provide(const void *content, unsigned long len);
