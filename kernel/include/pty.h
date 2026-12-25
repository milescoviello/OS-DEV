#pragma once

int  pty_open(void);
long pty_read(int id, void *buf, unsigned long max);
long pty_write(int id, const void *buf, unsigned long len);
int  pty_close(int id);
int  pty_ref(int id);
void pty_disown(int id);
int  pty_ctl(int id, int cmd, int arg);
int  pty_ready(int id);
int  pty_writable(int id);
unsigned long pty_lost_bytes(void);
long pty_nread(int id);
int  pty_pts_valid(int n);
void pty_release_pid(int pid);
