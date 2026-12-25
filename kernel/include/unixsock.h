#pragma once

extern int g_unix_verbose;
int  unix_listen(const char *path);
int  unix_connect(const char *path);
int  unix_accept(int lid);
long unix_send(int ep, const void *buf, unsigned long len);
long unix_recv(int ep, void *buf, unsigned long max);
int  unix_close(int ep);
int  unix_wait_any(const int *eps, int n);
int  unix_socketpair(int *a, int *b);
int  unix_readable(int ep);
int  unix_peer_pid(int ep);
long unix_send_ex(int ep, const void *buf, unsigned long len, int nb);
int  unix_pending(int lid);
int  unix_accept_nb(int lid);
int  unix_unlisten(int lid);
int  unix_shutdown(int ep, int how);
