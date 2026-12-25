#pragma once

int  pipe_new(void);
long pipe_read(int idx, void *buf, unsigned long max);
long pipe_write(int idx, const void *buf, unsigned long len);
int  pipe_readable(int idx);
void pipe_state(int idx, int *r_open, int *w_open, int *queued, int *had_writer);
#define PIPE_EAGAIN (-11)
long pipe_write_ex(int idx, const void *buf, unsigned long len, int nb);
int  pipe_writable(int idx);
long pipe_splice(int in, int out, unsigned long max);
long pipe_tee(int in, int out, unsigned long max);
void pipe_open_end(int idx, int write_end);
void pipe_close_end(int idx, int write_end);
