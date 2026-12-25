#pragma once

void net_demo(void);
void net_rx_service(void);
unsigned long long net_arp_answered(void);

#include <stdint.h>
int net_ping_gateway(void);
int net_ping_host(const char *host);
int dns_resolve(const char *host, uint8_t out_ip[4]);
int parse_ipv4(const char *s, uint8_t out[4]);
int http_get(const char *host, const char *path, char *out, int max);
int http_get_sse(const char *host, const char *path, char *out, int max);

int ws_open(const char *url, int *status);
int ws_exchange(int id, const char *sendbuf, int sendtot, char *out, int outmax, int *nrecv);
int ws_serve(uint16_t port, char *lastmsg, int lastmax, int *nframes);
int http_post(const char *host, const char *path, const char *ctype, const char *body, int bodylen, char *out, int max);

typedef struct {
    uint8_t  ip[4], gw[6];
    uint16_t sport, dport;
    uint32_t myseq, theirseq;
    int      up;
    int      errno_hint;
    int      ooo_idx;
} tcp_conn;

int  tcp_connect(tcp_conn *c, const uint8_t ip[4], uint16_t port);
int  tcp_write(tcp_conn *c, const uint8_t *data, int len);
int  tcp_read(tcp_conn *c, uint8_t *out, int max, uint64_t ticks);
void tcp_close(tcp_conn *c);
int  net_tcp_serve(uint16_t port, const uint8_t *resp, int resp_len,
                   uint8_t *reqbuf, int reqmax, uint64_t timeout_ticks);
int  net_tcp_accept(uint16_t port, uint8_t *reqbuf, int reqmax, uint64_t timeout_ticks);
int  net_tcp_respond(const uint8_t *resp, int resp_len);
int  net_tcp_accept_open(uint16_t port, uint64_t timeout_ticks);
long net_tcp_accept_recv(uint8_t *out, int max, uint64_t timeout_ticks);
int  net_tcp_accept_send(const uint8_t *data, int len);
void net_tcp_accept_close(void);
int  net_tcp_accept_ready(uint16_t port);
int  net_tcp_accept_readable(void);

const uint8_t *net_ip(void);
int net_have_lease(void);
const uint8_t *net_gw(void);
const uint8_t *net_mask(void);
const uint8_t *net_gateway(void);
const uint8_t *net_mac(void);
const uint8_t *net_dns(void);
int net_proc(char *buf, int max);
int net_dhcp(void);
long net_tftp_get(const char *server, const char *filename, void *out, uint32_t max);
int  net_sntp(void);
int  net_udp_send(const uint8_t dstip[4], uint16_t dport, uint16_t sport, const void *payload, int plen);
int  net_udp_recv(uint16_t sport, void *buf, int max, uint8_t srcip[4], uint16_t *srcport, int timeout_ms);
long net_udp_nread(uint16_t sport);
int  net_raw_send(const void *frame, int len);
int  net_raw_recv(void *buf, int max, int timeout_ms);
#define NET_SOCK_EAGAIN (-11)
int  net_tcp_sock_open(void);
int  net_tcp_sock_readable(int idx);
long net_tcp_sock_nread(int idx);
int  net_tcp_sock_bufbytes(void);
int  net_tcp_sock_writable(int idx);
int  net_tcp_sock_set_nonblock(int idx, int on);
int  net_udp_readable(uint16_t sport);
int  net_tcp_sock_connect(int idx, const uint8_t ip[4], uint16_t port);
long net_tcp_sock_send(int idx, const void *buf, int len);
long net_tcp_sock_recv(int idx, void *buf, int max);
void net_tcp_sock_ref(int idx);
void net_tcp_sock_close(int idx);
int  net_tcp_sock_setopt(int idx, int level, int optname, int val);
int  net_tcp_sock_getopt(int idx, int level, int optname, int *val);
int  net_tcp_sock_getname(int idx, uint8_t out[6]);
int  net_tcp_sock_getpeer(int idx, uint8_t out[6]);
long netfs_read(const char *sub, void *buf, unsigned long max);
long netfs_write(const char *sub, const void *buf, unsigned long len);

int  cookie_header_for(const char *host, const char *path, int secure, char *out, int max);
int  cookie_script_view(const char *host, const char *path, int secure, char *out, int max);
int  cookie_harvest_from(const char *host, const char *path, const char *resp, int len);
int  cookie_set_one(const char *host, const char *path, const char *hdr);
void cookie_reset(void);
