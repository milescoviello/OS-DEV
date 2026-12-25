#pragma once

int  flock_op(const char *path, int pid, int op);
void flock_release_pid(int pid);
int  flock_format(char *b, int max);
int  rlock_set(const char *path, int pid, int type, long start, long len, int can_block);
int  rlock_get(const char *path, int pid, int type, long start, long len,
               int *out_pid, int *out_type, long *out_start, long *out_len);
