#pragma once
#include <stdint.h>

#define IN_MODIFY    0x00000002u
#define IN_MOVED_TO  0x00000080u
#define IN_CREATE    0x00000100u
#define IN_DELETE    0x00000200u

int  inotify_new(void);
int  inotify_add(int idx, const char *path, uint32_t mask);
int  inotify_rm(int idx, int wd);
void inotify_ref(int idx);
void inotify_free(int idx);
int  inotify_ready(int idx);
long inotify_nread(int idx);
long inotify_read(int idx, void *buf, unsigned long max);
void inotify_feed(char op, const char *path);
