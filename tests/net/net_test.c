#include <stdint.h>
#include <stdio.h>

static const uint8_t *g_pkt; static int g_pktlen, g_consumed;
static uint64_t g_stub_rx_total;
uint64_t nic_rx_total(void) { return g_stub_rx_total; }

int nic_receive(void *out, uint16_t max) {
    if (g_consumed) return 0;
    g_consumed = 1;
    g_stub_rx_total++;
    int n = g_pktlen; if (n > max) n = max;
    for (int i = 0; i < n; i++) ((uint8_t *)out)[i] = g_pkt[i];
    return n;
}
static uint64_t g_ticks;
uint64_t timer_ticks(void) { return g_ticks++; }
int nic_init(void) { return 0; }
const char *nic_name(void) { return "fuzz"; }
static const uint8_t g_mac[6] = { 2, 0, 0, 0, 0, 1 };
const uint8_t *nic_mac(void) { return g_mac; }
int nic_send(const void *frame, uint16_t len) { (void)frame; return len; }
void task_sleep_ms(uint64_t ms) { (void)ms; }
void kprintf(const char *fmt, ...) { (void)fmt; }
int tls_get(const char *h, const char *p, uint8_t *o, int m, uint32_t s) {
    (void)h; (void)p; (void)o; (void)m; (void)s; return -1;
}
int tls_cert_status(void)    { return -2; }
int tls_chain_anchored(void) { return 0; }
int tls_host_match(void)     { return -2; }
struct rtc_time;
void rtc_set(const struct rtc_time *t) { (void)t; }
const char *tls_leaf_cn(void)     { return ""; }
const char *tls_leaf_expiry(void) { return ""; }
int  tls_ws_open(const char *host, uint32_t seed) { (void)host; (void)seed; return -1; }
int  tls_ws_write(const uint8_t *data, int len)   { (void)data; (void)len; return -1; }
int  tls_ws_read(uint8_t *out, int max)           { (void)out; (void)max; return -1; }
void tls_ws_close(void) {}
#include <stddef.h>
extern void *malloc(size_t); extern void free(void *);
void *kmalloc(size_t n) { return malloc(n); }
void  kfree(void *p)    { free(p); }

#include "net.c"

int cookie_header_for(const char *host, const char *path, int secure, char *out, int max) { return 0; }
int cookie_script_view(const char *host, const char *path, int secure, char *out, int max) { return 0; }
int cookie_harvest_from(const char *host, const char *path, const char *resp, int len) { return 0; }
void cookie_reset(void) { }

static uint32_t rs = 0x9E3779B9u;
static uint32_t xr(void) { rs ^= rs << 13; rs ^= rs >> 17; rs ^= rs << 5; return rs; }

int main(void) {
    uint8_t buf[2048]; uint8_t *tcp; int dlen;
    const uint8_t dip[4] = { 10, 0, 2, 2 };
    uint8_t fuzz[1600];
    const int ITERS = 150000;

    for (int i = 0; i < ITERS; i++) {
        int n = 14 + (int)(xr() % 90);
        for (int j = 0; j < n; j++) fuzz[j] = (uint8_t)xr();
        if (i & 1) {
            fuzz[12] = 0x08; fuzz[13] = 0x00; fuzz[14] = 0x45;
            if (n > 23) fuzz[23] = 6;
        }
        g_pkt = fuzz; g_pktlen = n; g_consumed = 0; g_ticks = 0;
        tcp_recv_seg(buf, sizeof buf, dip, 1234, 80, 4, &tcp, &dlen);
    }

    static struct ooo_state fuzz_o;
    for (int i = 0; i < ITERS; i++) {
        uint32_t theirseq = xr();
        uint32_t seq = theirseq + xr();
        int dl = (int)(xr() % 1600);
        for (int j = 0; j < dl; j++) fuzz[j] = (uint8_t)xr();
        ooo_store(&fuzz_o, theirseq, seq, fuzz, dl);
    }

    {
        int idx = 0;
        for (int i = 0; i < TCPSOCK_N; i++) if (!g_tcpsock[i].used) { idx = i; break; }
        g_tcpsock[idx].used = 1; g_tcpsock[idx].refs = 1;
        g_tcpsock[idx].eof = 0; g_tcpsock[idx].c.up = 1;
        g_tcpsock[idx].nonblock = 0;
        g_tcpsock[idx].opt_rcvtimeo = 10;
        g_tcpsock[idx].rxhead = g_tcpsock[idx].rxtail = 0;
        g_consumed = 1;

        long quiet = net_tcp_sock_recv(idx, buf, (int)sizeof buf);
        if (quiet != NET_SOCK_EAGAIN) {
            printf("nettest: FAIL a quiet socket answered %ld, not EAGAIN (%d)"
                   " -- a timeout is being reported as END OF STREAM\n", quiet, NET_SOCK_EAGAIN);
            return 1;
        }
        printf("nettest: ok  a socket with no data YET answers EAGAIN, not EOF\n");

        g_tcpsock[idx].eof = 1;
        long ended = net_tcp_sock_recv(idx, buf, (int)sizeof buf);
        if (ended != 0) {
            printf("nettest: FAIL a closed socket answered %ld, not 0 (EOF)\n", ended);
            return 1;
        }
        g_tcpsock[idx].eof = 0; g_tcpsock[idx].c.up = 0;
        if (net_tcp_sock_recv(idx, buf, (int)sizeof buf) != 0) {
            printf("nettest: FAIL a down connection did not answer 0 (EOF)\n");
            return 1;
        }
        printf("nettest: ok  ...and a genuinely closed one still answers 0\n");
        g_tcpsock[idx].used = 0;
    }

    printf("nettest: %d tcp_recv_seg + %d ooo_store fuzz iters — ASan/UBSan clean\n", ITERS, ITERS);
    return 0;
}
