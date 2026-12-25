#pragma once

extern int g_unix_verbose;
int  unix_listen(const char *path);
long unix_recv(int ep, void *buf, unsigned long max);
int  unix_close(int ep);
int  unix_readable(int ep);
int  unix_peer_pid(int ep);
long unix_send_ex(int ep, const void *buf, unsigned long len, int nb);
int  unix_pending(int lid);
int  unix_accept_nb(int lid);
