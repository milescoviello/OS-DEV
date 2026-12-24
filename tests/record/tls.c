#include "record.h"
#include <arpa/inet.h>
#define TLS_RING3
#define AES_RING3
#define ECDSA_RING3
static int smp_current_cpu(void) { return 0; }
#define K K256
#include <sha256.c>
#undef K
#define K K512
#define ror ror64
#include <sha512.c>
#undef K
#undef ror
#include <aes.c>
#include <aesgcm.c>
#include <chachapoly.c>
#include <hkdf.c>
#include <x25519.c>
#undef M
#undef S
#undef A
#undef Z
#include <bignum.c>
#include <rsa.c>
#include <ecdsa.c>
#include <x509.c>
#include <rootca.c>
#define startsw startsw_url
#include <url.c>
#define fill fill_records
#define rng_seed tls_rng_seed
#include <tls.c>
#undef fill
#undef rng_seed

static uint8_t stream[8192], sent[8192];
static int stream_len, stream_at, sent_len;

void kprintf(const char *fmt, ...) { (void)fmt; }
int parse_ipv4(const char *s, uint8_t out[4]) { memset(out, 0, 4); return 0; }
int dns_resolve(const char *host, uint8_t out[4]) { return -1; }
int tcp_connect(tcp_conn *c, const uint8_t ip[4], uint16_t port) { memset(c, 0, sizeof *c); c->up = 1; return 0; }
void tcp_close(tcp_conn *c) { c->up = 0; }
int tcp_write(tcp_conn *c, const uint8_t *data, int len) {
    if (sent_len + len > (int)sizeof sent) return -1;
    memcpy(sent + sent_len, data, len);
    sent_len += len;
    return len;
}
int tcp_read(tcp_conn *c, uint8_t *out, int max, uint64_t ticks) {
    int n = stream_len - stream_at;
    if (n > 700) n = 700;
    if (n > max) n = max;
    memcpy(out, stream + stream_at, n);
    stream_at += n;
    return n ? n : -1;
}
void rtc_now(struct rtc_time *t) { *t = (struct rtc_time){ 2026, 12, 25, 12, 0, 0 }; }

static size_t load(const char *name, uint8_t *out, size_t max) {
    char path[200];
    snprintf(path, sizeof path, "tests/recorded/tls/%s", name);
    FILE *f = fopen(path, "rb");
    if (!f) { perror(path); exit(1); }
    size_t n = fread(out, 1, max, f);
    fclose(f);
    return n;
}

static void sessions(void) {
    static const char *const NAMES[] = { "ec-aes", "rsa-chacha", "wrong-host", "out-of-date", "example-com" };
    static const char *const HOSTS[] = { "ec.test:9441", "rsa.test:9442", "other.test:9443", "old.test:9444", "example.com" };
    static uint8_t out[8000];
    for (int i = 0; i < 5; i++) {
        char file[64];
        snprintf(file, sizeof file, "%s.server", NAMES[i]);
        for (int change = 0; change < 40; change++) {
            stream_len = (int)load(file, stream, sizeof stream);
            stream_at = sent_len = 0;
            if (change) { size_t at = rng_below(stream_len); stream[at] ^= (uint8_t)(1 + rng_below(255)); }
            int n = tls_get(HOSTS[i], "/", out, sizeof out, 12345);
            fold_number(n);
            if (n > 0) fold(out, n);
            fold(sent, sent_len);
            if (!change) {
                fold_number(tls_cert_status()); fold_number(tls_host_match()); fold_number(tls_chain_anchored());
                fold(tls_leaf_cn(), strlen(tls_leaf_cn())); fold(tls_leaf_expiry(), strlen(tls_leaf_expiry()));
            }
        }
        record_fold(NAMES[i]);
    }
}

static void certificates(void) {
    static const char *const FILES[] = { "ec.der", "rsa.der", "mid.der" };
    static const char *const HOSTS[] = { "ec.test", "a.wild.test", "a.b.wild.test", "wild.test", "RSA.test", "", "Test Intermediate" };
    for (int i = 0; i < 3; i++) {
        uint8_t der[2048];
        size_t len = load(FILES[i], der, sizeof der);
        for (int change = 0; change < 4000; change++) {
            uint8_t *copy = malloc(len);
            memcpy(copy, der, len);
            for (int k = change ? 1 + rng_below(3) : 0; k > 0; k--) { size_t at = rng_below(len); copy[at] = (uint8_t)rng_next(); }
            x509_cert c;
            int ok = x509_parse(copy, len, &c);
            fold_number(ok);
            if (ok == 0) {
                fold(c.subject_cn, strlen(c.subject_cn));
                fold_number(c.key_alg);
                fold(c.key, c.key_len);
                for (int h = 0; h < 7; h++) fold_number(host_matches_cert(HOSTS[h], &c));
                fold_number(c.san_capped);
                fold_number(x509_time_cmp(c.not_before, 2026, 12, 25, 12, 0, 0) <= 0);
                fold_number(x509_time_cmp(c.not_after, 2026, 12, 25, 12, 0, 0) < 0);
            }
            free(copy);
        }
    }
    record_fold("certificates");
}

int main(void) {
    rng_seed(0x7715);
    sessions();
    certificates();
    return 0;
}
