#include "record.h"
static int smp_current_cpu(void) { return 0; }
static int task_pin_here(void) { return 0; }
static void task_unpin(int cpu) { (void)cpu; }
#define SHA256_K K
#include <sha256.c>
#undef SHA256_K
#define K K512
#define ror ror64
#include <sha512.c>
#undef K
#undef ror
#define AES_RING3
#define ECDSA_RING3
#include <aes.c>
#include <aesgcm.c>
#undef BLOCK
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
#include <sha1.h>
#include "../crypto/sigvectors.h"

static uint8_t data[5000];
static void fill(uint8_t *p, size_t n) { for (size_t i = 0; i < n; i++) p[i] = (uint8_t)rng_next(); }

static size_t unhex(uint8_t *out, const char *hex) {
    size_t n = strlen(hex) / 2;
    for (size_t i = 0; i < n; i++) { unsigned v; sscanf(hex + 2 * i, "%2x", &v); out[i] = (uint8_t)v; }
    return n;
}

static void hashes(void) {
    uint8_t out[64];
    for (size_t n = 0; n <= 300; n++) {
        fill(data, n);
        sha1_hash(data, n, out); fold(out, 20);
        sha256(data, n, out); fold(out, 32);
        sha384(data, n, out); fold(out, 48);
        sha512(data, n, out); fold(out, 64);
    }
    record_fold("hashes");
}

static void ciphers(void) {
    static uint8_t out[5000], back[5000];
    uint8_t key[32], nonce[16], aad[80], tag[16];
    for (int i = 0; i < 600; i++) {
        size_t n = i < 200 ? (size_t)i : rng_below(3000), aad_len = rng_below(80);
        fill(key, 32); fill(nonce, 16); fill(aad, 80); fill(data, n);
        aes128_gcm_encrypt(out, tag, data, n, aad, aad_len, key, nonce);
        fold(out, n); fold(tag, 16);
        fold_number(aes128_gcm_decrypt(back, out, n, aad, aad_len, tag, key, nonce));
        chacha20poly1305_encrypt(out, tag, data, n, aad, aad_len, key, nonce);
        fold(out, n); fold(tag, 16);
        fold_number(chacha20poly1305_decrypt(back, out, n, aad, aad_len, tag, key, nonce));
        memcpy(back, data, n);
        aes128_ctr(back, n, key, nonce);
        fold(back, n);
        chacha20_keystream(out, n, key, (uint32_t)rng_next(), nonce);
        fold(out, n);
    }
    record_fold("ciphers");
}

static void derivation(void) {
    static const char *const LABELS[] = { "finished", "c hs traffic", "key", "iv", "" };
    uint8_t key[200], secret[32], out[600];
    for (int i = 0; i < 400; i++) {
        size_t key_len = rng_below(200), n = rng_below(1000), info = rng_below(255), want = rng_below(600);
        fill(key, sizeof key); fill(data, 1000); fill(secret, 32);
        hmac_sha256(key, key_len, data, n, out); fold(out, 32);
        hkdf_extract(key, key_len, data, n, out); fold(out, 32);
        fold_number(hkdf_expand(secret, data, info, out, want)); fold(out, want);
        fold_number(hkdf_expand_label(secret, LABELS[i % 5], data, info, out, want)); fold(out, want);
    }
    record_fold("derivation");
}

static void exchange(void) {
    uint8_t scalar[32], point[32], out[32];
    for (int i = 0; i < 60; i++) {
        fill(scalar, 32);
        if (i % 4 == 0) memset(point, i % 8 ? 0xFF : 0, 32); else fill(point, 32);
        x25519(out, scalar, point); fold(out, 32);
        x25519_base(out, scalar); fold(out, 32);
    }
    record_fold("exchange");
}

static void signatures(void) {
    uint8_t h32[32], h48[48], pub[97], sig[600], n[600], e[8];
    sha256((const uint8_t *)ECDSA_MSG, strlen(ECDSA_MSG), h32);
    sha384((const uint8_t *)ECDSA_MSG, strlen(ECDSA_MSG), h48);
    for (int curve = 0; curve < 2; curve++) {
        size_t pl = unhex(pub, curve ? P384_PUB_HEX : P256_PUB_HEX), sl = unhex(sig, curve ? P384_SIG_HEX : P256_SIG_HEX);
        for (int i = 0; i < 80; i++) {
            uint8_t p[97], s[600];
            memcpy(p, pub, pl); memcpy(s, sig, sl);
            size_t cut = i % 8 == 7 ? rng_below(sl) : sl;
            if (i % 8 >= 1 && i % 8 <= 4) { size_t at = rng_below(sl); s[at] = (uint8_t)rng_next(); }
            if (i % 8 == 5) p[rng_below(pl)] ^= 1;
            fold_number(curve ? ecdsa_p384_verify_der(p, pl, h48, s, cut) : ecdsa_p256_verify_der(p, pl, h32, s, cut));
        }
    }
    record_fold("ecdsa");
    sha256((const uint8_t *)RSA_MSG, strlen(RSA_MSG), h32);
    size_t nl = unhex(n, RSA_N_HEX), el = unhex(e, RSA_E_HEX), sl = unhex(sig, RSA_SIG_HEX);
    for (int i = 0; i < 40; i++) {
        uint8_t s[600];
        memcpy(s, sig, sl);
        if (i % 2) { size_t at = rng_below(sl); s[at] ^= (uint8_t)(1 + rng_below(255)); }
        fold_number(rsa_pkcs1_sha256_verify(n, nl, e, el, s, sl, h32));
        fold_number(rsa_pss_sha256_verify(n, nl, e, el, s, sl, h32));
        fold_number(rsa_pkcs1_sha384_verify(n, nl, e, el, s, sl - (i % 3 == 0), h48));
    }
    record_fold("rsa");
}

static void keys(void) {
    for (int i = 0; i < 20000; i++) {
        size_t n = rng_below(24), nl = 0, el = 0;
        const uint8_t *np = data, *ep = data;
        uint8_t *exact = malloc(n ? n : 1);
        fill(exact, n);
        static const uint8_t TAGS[] = { 0x30, 0x02, 0x00, 0x01, 0x03, 0x05, 0x81, 0x82, 0x08, 0x10 };
        for (size_t k = 0; k < n; k++) if (rng_below(4)) exact[k] = TAGS[rng_below(sizeof TAGS)];
        int ok = rsa_pubkey_parse(exact, n, &np, &nl, &ep, &el);
        fold_number(ok);
        if (ok == 0) { fold(np, nl); fold(ep, el); }
        free(exact);
    }
    record_fold("rsa keys");
}

int main(void) {
    rng_seed(0x5EED);
    hashes();
    ciphers();
    derivation();
    exchange();
    signatures();
    keys();
    return 0;
}
