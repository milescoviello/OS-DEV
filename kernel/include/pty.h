#pragma once

int  pty_open(void);
long pty_read(int id, void *buf, unsigned long max);
long pty_write(int id, const void *buf, unsigned long len);
int  pty_close(int id);
int  pty_ctl(int id, int cmd, int arg);
void pty_release_pid(int pid);
