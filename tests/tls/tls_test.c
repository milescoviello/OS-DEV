#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#include "net.h"
#include "rtc.h"
#include "smp.h"

void kprintf(const char *fmt, ...) { (void)fmt; }
void rtc_now(struct rtc_time *t) { t->year = 2000; t->month = 1; t->day = 1; t->hour = 0; t->min = 0; t->sec = 0; }
void smp_parallel_for(int n, smp_fn fn, void *ctx) { (void)n; (void)fn; (void)ctx; }
int  tcp_read(tcp_conn *c, uint8_t *out, int max, uint64_t ticks) { (void)c; (void)out; (void)max; (void)ticks; return -1; }
int  tcp_write(tcp_conn *c, const uint8_t *data, int len) { (void)c; (void)data; return len; }
int  tcp_connect(tcp_conn *c, const uint8_t ip[4], uint16_t port) { (void)c; (void)ip; (void)port; return 0; }
void tcp_close(tcp_conn *c) { (void)c; }
int  dns_resolve(const char *host, uint8_t out_ip[4]) { (void)host; (void)out_ip; return -1; }
int  parse_ipv4(const char *s, uint8_t out[4]) { (void)s; (void)out; return -1; }
int  smp_current_cpu(void) { return 0; }

#include "../../kernel/tls.c"

static int fails, checks;

static uint32_t rs = 0xC0FFEEu;
static uint32_t xr(void) { rs ^= rs << 13; rs ^= rs >> 17; rs ^= rs << 5; return rs; }

static void feed_record(const uint8_t *bytes, int n, int maxn) {
    tls t;
    for (int i = 0; i < (int)sizeof(t.rbuf); i++) t.rbuf[i] = 0;
    int cap = n; if (cap > (int)sizeof(t.rbuf)) cap = (int)sizeof(t.rbuf);
    for (int i = 0; i < cap; i++) t.rbuf[i] = bytes[i];
    t.rhead = 0; t.rtail = cap; t.tcp = 0;
    uint8_t out[20000];
    int type, outlen;
    checks++;
    int rc = read_record(&t, &type, out, maxn, &outlen);
    if (rc == 0) {
        if (outlen < 0 || outlen > maxn || outlen > 18432) {
            printf("  FAIL read_record: rc=0 but outlen=%d (maxn=%d)\n", outlen, maxn);
            fails++;
        }
    } else if (rc != -1) {
        printf("  FAIL read_record: rc=%d (expected 0 or -1)\n", rc);
        fails++;
    }
}

static void feed_certmsg(const uint8_t *m, int mlen) {
    tls t;
    t.leaf_key_len = 0; t.host_ok = -2; t.cert_time_ok = -2; t.tcp = 0;
    checks++;
    int rc = tls_capture_leaf_key(&t, m, mlen, "example.com");
    if (rc != 0 && rc != -1) {
        printf("  FAIL tls_capture_leaf_key: rc=%d (expected 0 or -1)\n", rc);
        fails++;
    }
    if (t.leaf_key_len < 0 || t.leaf_key_len > (int)sizeof(t.leaf_key)) {
        printf("  FAIL tls_capture_leaf_key: leaf_key_len=%d out of range\n", t.leaf_key_len);
        fails++;
    }
}

static int build_certmsg(uint8_t *m, int certlen) {
    int p = 0;
    m[p++] = 0;
    int listlen = 3 + certlen + 2;
    m[p++] = (listlen >> 16) & 0xFF; m[p++] = (listlen >> 8) & 0xFF; m[p++] = listlen & 0xFF;
    m[p++] = (certlen >> 16) & 0xFF; m[p++] = (certlen >> 8) & 0xFF; m[p++] = certlen & 0xFF;
    for (int i = 0; i < certlen; i++) m[p++] = (uint8_t)(0x30 + i);
    m[p++] = 0; m[p++] = 0;
    return p;
}

int main(void) {
    printf("TLS framing fuzz (read_record + tls_capture_leaf_key)\n");

    {
        uint8_t r[64] = { 23, 0x03, 0x03, 0x00, 0x08, 1,2,3,4,5,6,7,8 };
        tls t; t.rhead = 0; t.rtail = 13; t.tcp = 0;
        for (int i = 0; i < 13; i++) t.rbuf[i] = r[i];
        uint8_t out[64]; int type, outlen;
        checks++;
        if (read_record(&t, &type, out, sizeof(out), &outlen) != 0 || type != 23 || outlen != 8 ||
            out[0] != 1 || out[7] != 8) { printf("  FAIL: valid record did not round-trip\n"); fails++; }
    }
    {
        uint8_t r[8] = { 23, 0x03, 0x03, 0xFF, 0xFF };
        feed_record(r, 5, 16);
    }
    {
        uint8_t m[512]; int n = build_certmsg(m, 40);
        feed_certmsg(m, n);
        feed_certmsg(m, n - 1);
        feed_certmsg(m, 4);
        feed_certmsg(m, 1);
        feed_certmsg(m, 0);
    }

    uint8_t base[4096]; int baselen = build_certmsg(base, 200);
    for (int it = 0; it < 300000; it++) {
        uint8_t m[4096];
        int n = baselen;
        for (int i = 0; i < n; i++) m[i] = base[i];
        int muts = 1 + (xr() % 6);
        for (int k = 0; k < muts; k++) {
            int pos = xr() % n;
            uint32_t op = xr() % 4;
            if      (op == 0) m[pos] = (uint8_t)xr();
            else if (op == 1) m[pos] ^= (uint8_t)(1 << (xr() & 7));
            else if (op == 2) m[pos] = 0xFF;
            else              n = 1 + (xr() % n);
        }
        feed_certmsg(m, n);
    }

    for (int it = 0; it < 300000; it++) {
        uint8_t r[600];
        int n = 5 + (xr() % 500);
        for (int i = 0; i < n; i++) r[i] = (uint8_t)xr();
        r[0] = (uint8_t)(20 + (xr() % 5));
        feed_record(r, n, (int)(xr() % 20001));
    }

    for (int it = 0; it < 200000; it++) {
        uint8_t b[300];
        int n = xr() % (int)sizeof(b);
        for (int i = 0; i < n; i++) b[i] = (uint8_t)xr();
        feed_certmsg(b, n);
        feed_record(b, n, (int)(xr() % 20001));
    }

    if (fails) { printf("FAIL: %d/%d checks failed\n", fails, checks); return 1; }
    printf("PASS: %d checks, TLS record + cert-chain framing OOB-clean under fuzz\n", checks);
    return 0;
}
