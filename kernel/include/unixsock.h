#pragma once

extern int g_unix_verbose;
int  unix_listen(const char *path);
int  unix_connect(const char *path);
int  unix_accept(int lid);
long unix_send(int ep, const void *buf, unsigned long len);
long unix_recv(int ep, void *buf, unsigned long max);
int  unix_ref(int ep);
int  unix_close(int ep);
int  unix_wait_any(const int *eps, int n);
int  unix_socketpair(int *a, int *b);
void unix_peer_readers(int ep, int *ntid, int *lasttid, unsigned long *calls);
int  unix_ep_conn(int ep);
int  unix_readable(int ep);
int  unix_writable(int ep);
long unix_nread(int ep);
long unix_txqueued(int ep);
int  unix_txroom(int ep);
int  unix_peer_reader_waiting(int ep);
int  unix_peer_pid(int ep);
int  unix_ring_bytes(void);
#define UNIX_EAGAIN (-11)
long unix_send_ex(int ep, const void *buf, unsigned long len, int nb);
int  unix_pending(int lid);
int  unix_accept_nb(int lid);
int  unix_unlisten(int lid);
int  unix_shutdown(int ep, int how);
int  unix_format(char *b, int max);
