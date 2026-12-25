#pragma once
#include <stdint.h>

#define NETCON_PORT 2323

typedef struct {
    uint8_t ip[4], gateway[4], dns[4], mac[6];
    int     is_leased;
} net_settings_t;

typedef struct {
    uint32_t id;
    int      up;
} tcp_conn;

net_settings_t net_settings(void);
int  net_dhcp(void);
void net_demo(void);
void net_rx_service(void);
void netcon_task(void);

int  dns_resolve(const char *host, uint8_t out_ip[4]);
int  parse_ipv4(const char *s, uint8_t out[4]);

int http_get(const char *host, const char *path, char *out, int max);
int http_get_sse(const char *host, const char *path, char *out, int max);
int http_post(const char *host, const char *path, const char *ctype, const char *body, int bodylen, char *out, int max);

int ws_open(const char *url, int *status);
int ws_exchange(int id, const char *sendbuf, int sendtot, char *out, int outmax, int *nrecv);

int  tcp_connect(tcp_conn *c, const uint8_t ip[4], uint16_t port);
int  tcp_write(tcp_conn *c, const uint8_t *data, int len);
int  tcp_read(tcp_conn *c, uint8_t *out, int max, uint64_t ticks);
void tcp_close(tcp_conn *c);




