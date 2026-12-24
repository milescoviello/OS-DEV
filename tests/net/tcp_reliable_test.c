#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stddef.h>

static uint64_t g_now;
uint64_t timer_ticks(void) { return g_now++; }

static uint8_t tn_buf[1024][1600]; static int tn_len[1024]; static int tn_head, tn_tail;
static void tn_push(const uint8_t *f, int len) {
    int nx = (tn_tail + 1) % 1024; if (nx == tn_head) return;
    memcpy(tn_buf[tn_tail], f, len); tn_len[tn_tail] = len; tn_tail = nx;
}
static uint64_t g_stub_rx_total;
uint64_t nic_rx_total(void) { return g_stub_rx_total; }

int nic_receive(void *out, uint16_t max) {
    if (tn_head == tn_tail) return 0;
    int len = tn_len[tn_head]; if (len > (int)max) len = max;
    memcpy(out, tn_buf[tn_head], len); tn_head = (tn_head + 1) % 1024;
    g_stub_rx_total++;
    return len;
}

static uint16_t r16(const uint8_t *p) { return (uint16_t)((p[0] << 8) | p[1]); }
static uint32_t r32(const uint8_t *p) { return ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) | ((uint32_t)p[2] << 8) | p[3]; }
static void w16(uint8_t *p, uint16_t v) { p[0] = (uint8_t)(v >> 8); p[1] = (uint8_t)v; }
static void w32(uint8_t *p, uint32_t v) { p[0] = (uint8_t)(v >> 24); p[1] = (uint8_t)(v >> 16); p[2] = (uint8_t)(v >> 8); p[3] = (uint8_t)v; }

static const uint8_t PEER_IP[4] = { 93, 184, 216, 34 };
static uint16_t NET_SPORT = 40000;
static const uint16_t PEER_PORT = 80;
static uint32_t peer_isn   = 0x11110000;
static uint32_t peer_wnd_adv = 65535;
static uint32_t data_isn;
static uint32_t peer_rcv_nxt;
static uint8_t  peer_data[300000];
static uint8_t  peer_rcvd[300000 / 8];

static int g_drop_first_n = 0;
static int32_t g_drop_seq = -1;

static void peer_send(uint32_t seq, uint32_t ack, uint8_t flags, const uint8_t *data, int dlen) {
    uint8_t f[1600]; memset(f, 0, sizeof f);
    w16(f + 12, 0x0800);
    uint8_t *ip = f + 14;
    ip[0] = 0x45; ip[9] = 6; w16(ip + 2, (uint16_t)(20 + 20 + dlen));
    memcpy(ip + 12, PEER_IP, 4);
    uint8_t *tcp = f + 34;
    w16(tcp + 0, PEER_PORT); w16(tcp + 2, NET_SPORT);
    w32(tcp + 4, seq); w32(tcp + 8, ack);
    tcp[12] = 5 << 4; tcp[13] = flags; w16(tcp + 14, (uint16_t)peer_wnd_adv);
    if (dlen > 0) memcpy(tcp + 20, data, dlen);
    tn_push(f, 34 + 20 + dlen);
}

static void peer_accept(uint32_t seq, const uint8_t *data, int dlen) {
    int32_t off = (int32_t)(seq - data_isn);
    if (off < 0 || off + dlen > (int)sizeof peer_data) return;
    for (int i = 0; i < dlen; i++) {
        peer_data[off + i] = data[i];
        peer_rcvd[(off + i) >> 3] |= (uint8_t)(1 << ((off + i) & 7));
    }
    for (;;) {
        int32_t p = (int32_t)(peer_rcv_nxt - data_isn);
        if (p < 0 || p >= (int)sizeof peer_data) break;
        if (!(peer_rcvd[p >> 3] & (1 << (p & 7)))) break;
        peer_rcv_nxt++;
    }
}

int nic_send(const void *frame, uint16_t len) {
    const uint8_t *f = frame;
    if (len < 34) return len;
    const uint8_t *ip = f + 14;
    int ihl = (ip[0] & 0x0F) * 4;
    const uint8_t *tcp = f + 14 + ihl;
    NET_SPORT = r16(tcp + 0);
    uint32_t seq = r32(tcp + 4);
    uint8_t flags = tcp[13];
    int thl = (tcp[12] >> 4) * 4;
    int iptot = r16(ip + 2);
    int dlen = iptot - ihl - thl; if (dlen < 0) dlen = 0;
    const uint8_t *data = f + 14 + ihl + thl;

    if (dlen > 0) {
        if (g_drop_first_n > 0) { g_drop_first_n--; return len; }
        if (g_drop_seq >= 0 && seq == (uint32_t)g_drop_seq) { g_drop_seq = -1; return len; }
        peer_accept(seq, data, dlen);
        peer_send(peer_isn, peer_rcv_nxt, 0x10 , 0, 0);
    }
    (void)flags;
    return len;
}

int nic_init(void) { return 0; }
const char *nic_name(void) { return "reliable-test"; }
static const uint8_t g_mac[6] = { 2, 0, 0, 0, 0, 1 };
const uint8_t *nic_mac(void) { return g_mac; }
void kprintf(const char *fmt, ...) { (void)fmt; }
void task_sleep_ms(uint64_t ms) { (void)ms; }
int tls_get(const char *h, const char *p, uint8_t *o, int m, uint32_t s) { (void)h;(void)p;(void)o;(void)m;(void)s; return -1; }
int tls_cert_status(void) { return -2; }
int tls_chain_anchored(void) { return 0; }
int tls_host_match(void) { return -2; }
struct rtc_time; void rtc_set(const struct rtc_time *t) { (void)t; }
const char *tls_leaf_cn(void) { return ""; }
const char *tls_leaf_expiry(void) { return ""; }
int  tls_ws_open(const char *host, uint32_t seed) { (void)host;(void)seed; return -1; }
int  tls_ws_write(const uint8_t *data, int len) { (void)data;(void)len; return -1; }
int  tls_ws_read(uint8_t *out, int max) { (void)out;(void)max; return -1; }
void tls_ws_close(void) {}
extern void *malloc(size_t); extern void free(void *);
void *kmalloc(size_t n) { return malloc(n); }
void  kfree(void *p) { free(p); }

#include "net.c"

int cookie_header_for(const char *host, const char *path, int secure, char *out, int max) { return 0; }
int cookie_script_view(const char *host, const char *path, int secure, char *out, int max) { return 0; }
int cookie_harvest_from(const char *host, const char *path, const char *resp, int len) { return 0; }
void cookie_reset(void) { }

static int fails;
#define CHECK(cond, msg) do { if (!(cond)) { printf("  FAIL: %s\n", msg); fails++; } else printf("  ok: %s\n", msg); } while (0)

static tcp_conn mkconn(void) {
    tcp_conn c; memset(&c, 0, sizeof c);
    memcpy(c.ip, PEER_IP, 4);
    memset(c.gw, 0xAA, 6);
    c.sport = NET_SPORT; c.dport = PEER_PORT;
    c.myseq = 0x22220000; c.theirseq = peer_isn + 1; c.up = 1;
    c.ooo_idx = 0;
    memset(&ooo_tab[0], 0, sizeof ooo_tab[0]);
    ooo_tab[0].used = 1;
    tcp_snd_open(c.ooo_idx, c.myseq, peer_wnd_adv);
    data_isn = c.myseq; peer_rcv_nxt = c.myseq;
    memset(peer_rcvd, 0, sizeof peer_rcvd);
    tn_head = tn_tail = 0;
    return c;
}
static int all_acked(tcp_conn *c) {
    struct ooo_state *o = ooo_lookup(c->ooo_idx);
    return o && o->snd_una == o->snd_nxt;
}
static void pump(tcp_conn *c) {
    uint8_t rb[2048];
    for (int i = 0; i < 5000 && c->up && !all_acked(c); i++) tcp_read(c, rb, sizeof rb, 100);
}
static int stream_ok(int n, uint8_t base) {
    if ((int)(peer_rcv_nxt - data_isn) != n) return 0;
    for (int i = 0; i < n; i++) if (peer_data[i] != (uint8_t)(base + (uint8_t)i)) return 0;
    return 1;
}
static uint8_t payload[80000];
static void fill(int n, uint8_t base) { for (int i = 0; i < n; i++) payload[i] = (uint8_t)(base + (uint8_t)i); }

int main(void) {
    printf("tcp_reliable_test: reliable-sender proof (retransmit + RTO + fast-rtx + flow control)\n");

    {
        tcp_conn c = mkconn(); int n = 8000; fill(n, 1);
        CHECK(tcp_write(&c, payload, n) == n, "no-loss: tcp_write returns full length");
        pump(&c);
        CHECK(all_acked(&c), "no-loss: every byte acknowledged");
        CHECK(stream_ok(n, 1), "no-loss: peer reassembled the exact 8000-byte stream");
    }

    {
        tcp_conn c = mkconn(); int n = 1000; fill(n, 7);
        g_drop_first_n = 1;
        CHECK(tcp_write(&c, payload, n) == n, "rto: tcp_write returns full length");
        pump(&c);
        CHECK(all_acked(&c), "rto: dropped segment recovered + acknowledged");
        CHECK(stream_ok(n, 7), "rto: peer got the exact 1000-byte stream after an RTO retransmit");
        { struct ooo_state *o = ooo_lookup(c.ooo_idx);
          CHECK(o && o->ssthresh < CWND_INIT, "rto: congestion control cut ssthresh below the initial window"); }
    }

    {
        tcp_conn c = mkconn(); int n = 20000; fill(n, 3);
        g_drop_seq = (int32_t)(0x22220000u + 2 * TCP_MSS);
        CHECK(tcp_write(&c, payload, n) == n, "fast-rtx: tcp_write returns full length");
        pump(&c);
        CHECK(all_acked(&c), "fast-rtx: gap filled + fully acknowledged");
        CHECK(stream_ok(n, 3), "fast-rtx: peer reassembled the exact 20000-byte stream");
        { struct ooo_state *o = ooo_lookup(c.ooo_idx);
          CHECK(o && o->ssthresh < CWND_INIT, "fast-rtx: congestion control halved ssthresh on the loss"); }
    }

    {
        tcp_conn c = mkconn(); int n = 60000; fill(n, 0x40);
        g_drop_first_n = 3;
        g_drop_seq = (int32_t)(0x22220000u + 10 * TCP_MSS);
        CHECK(tcp_write(&c, payload, n) == n, "multi-drop: tcp_write returns full length");
        pump(&c);
        CHECK(all_acked(&c), "multi-drop: all losses recovered + acknowledged");
        CHECK(stream_ok(n, 0x40), "multi-drop: peer reassembled the exact 60000-byte stream");
    }

    {
        peer_wnd_adv = 4000;
        tcp_conn c = mkconn(); int n = 40000; fill(n, 0x90);
        int maxflight = 0;
        CHECK(tcp_write(&c, payload, n) == n, "flow: tcp_write returns full length");
        struct ooo_state *o = ooo_lookup(c.ooo_idx);
        if (o && (int)(o->snd_nxt - o->snd_una) > maxflight) maxflight = (int)(o->snd_nxt - o->snd_una);
        pump(&c);
        CHECK(maxflight <= 4000, "flow: outstanding data never exceeded the 4000-byte peer window");
        CHECK(all_acked(&c) && stream_ok(n, 0x90), "flow: peer got the exact 40000-byte stream, window-paced");
        peer_wnd_adv = 65535;
    }

    {
        tcp_conn c = mkconn(); int n = 70000; fill(n, 0x11);
        CHECK(tcp_write(&c, payload, n) == n, "cwnd: tcp_write returns full length");
        pump(&c);
        struct ooo_state *o = ooo_lookup(c.ooo_idx);
        CHECK(o && o->cwnd > CWND_INIT, "cwnd: congestion window grew past the initial window on a clean transfer");
        CHECK(all_acked(&c) && (int)(peer_rcv_nxt - data_isn) == n, "cwnd: peer got the exact 70000-byte stream");
    }

    if (fails == 0) { printf("PASS: reliable TCP sender (retransmit/RTO/fast-rtx/flow control/congestion) verified\n"); return 0; }
    printf("FAIL: %d reliable-TCP check(s) failed\n", fails);
    return 1;
}
