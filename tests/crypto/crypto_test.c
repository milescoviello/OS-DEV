#include <stdint.h>
#include <string.h>
#include <stdio.h>
#include "sha256.h"
#include "sha512.h"
#include "aes.h"
#include "aesgcm.h"
#include "chachapoly.h"
#include "hkdf.h"
#include "x25519.h"
#include "ecdsa.h"
#include <pthread.h>
#include "rsa.h"
#include "sigvectors.h"
#include "smp.h"

int smp_current_cpu(void) { return 0; }


void smp_parallel_for(int n, smp_fn fn, void *ctx) {
    int chunks = 4, csz = (n + chunks - 1) / chunks;
    if (csz < 1) csz = 1;
    for (int lo = 0; lo < n; lo += csz) {
        int hi = lo + csz; if (hi > n) hi = n;
        fn(lo, hi, ctx);
    }
}

static int g_fails = 0;
static int hxd(char c) { return c <= '9' ? c - '0' : (c | 32) - 'a' + 10; }
static int H(uint8_t *out, const char *hex) {
    int n = 0; for (int i = 0; hex[i] && hex[i+1]; i += 2) out[n++] = (uint8_t)((hxd(hex[i]) << 4) | hxd(hex[i+1]));
    return n;
}
static void check(const char *name, const uint8_t *got, const char *want_hex, int len) {
    uint8_t want[128]; H(want, want_hex);
    if (memcmp(got, want, len) == 0) printf("  ok: %s\n", name);
    else { printf("  FAIL: %s\n", name); g_fails++; }
}

struct signature { const char *pub, *sig; int bits, valid; };

static void *verify_repeatedly(void *arg) {
    struct signature *s = arg;
    uint8_t pub[97], sig[300], digest[48];
    int pl = H(pub, s->pub), sl = H(sig, s->sig);
    if (s->bits == 256) sha256((const uint8_t *)ECDSA_MSG, strlen(ECDSA_MSG), digest);
    else                sha384((const uint8_t *)ECDSA_MSG, strlen(ECDSA_MSG), digest);
    for (int i = 0; i < 8; i++)
        s->valid += (s->bits == 256 ? ecdsa_p256_verify_der(pub, pl, digest, sig, sl)
                                    : ecdsa_p384_verify_der(pub, pl, digest, sig, sl)) == 0;
    return 0;
}

static void two_curves_at_once(void) {
    struct signature a = { P256_PUB_HEX, P256_SIG_HEX, 256, 0 }, b = { P384_PUB_HEX, P384_SIG_HEX, 384, 0 };
    pthread_t ta, tb;
    pthread_create(&ta, 0, verify_repeatedly, &a);
    pthread_create(&tb, 0, verify_repeatedly, &b);
    pthread_join(ta, 0);
    pthread_join(tb, 0);
    if (a.valid == 8 && b.valid == 8) printf("  ok: P-256 and P-384 checks at the same time\n");
    else { printf("  FAIL: checks at the same time: P-256 %d of 8, P-384 %d of 8 valid\n", a.valid, b.valid); g_fails++; }
}

int main(void) {
    uint8_t buf[256], k[64], iv[16], pt[256], ct[256], tag[16], dec[256];

    { uint8_t d[32]; sha256((const uint8_t *)"abc", 3, d);
      check("SHA-256(abc)", d, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", 32); }
    { uint8_t d[64]; sha512((const uint8_t *)"abc", 3, d);
      check("SHA-512(abc)", d,
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a"
        "2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f", 64); }
    { uint8_t d[48]; sha384((const uint8_t *)"abc", 3, d);
      check("SHA-384(abc)", d,
        "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed"
        "8086072ba1e7cc2358baeca134c825a7", 48); }

    { uint8_t mac[32]; hmac_sha256((const uint8_t *)"Jefe", 4,
        (const uint8_t *)"what do ya want for nothing?", 28, mac);
      check("HMAC-SHA256 (RFC4231 #2)", mac,
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843", 32); }

    { uint8_t ikm[22], salt[13], info[10], prk[32], okm[42];
      memset(ikm, 0x0b, 22); H(salt, "000102030405060708090a0b0c"); H(info, "f0f1f2f3f4f5f6f7f8f9");
      hkdf_extract(salt, 13, ikm, 22, prk);
      check("HKDF extract (RFC5869 #1)", prk,
        "077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5", 32);
      hkdf_expand(prk, info, 10, okm, 42);
      check("HKDF expand (RFC5869 #1)", okm,
        "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865", 42); }

    { uint8_t zeros[32] = {0}, early[32], eh[32], derived[32];
      hkdf_extract(zeros, 32, zeros, 32, early);
      check("TLS1.3 early secret (RFC8448)", early,
        "33ad0a1c607ec03b09e6cd9893680ce210adf300aa1f2660e1b22e10f170f92a", 32);
      sha256((const uint8_t *)"", 0, eh);
      tls13_derive_secret(early, "derived", eh, derived);
      check("TLS1.3 Derive-Secret 'derived'", derived,
        "6f2615a108c702c5678f54fc9dbab69716c076189c48250cebeac3576c3611ba", 32); }

    { H(k, "000102030405060708090a0b0c0d0e0f"); H(buf, "00112233445566778899aabbccddeeff");
      aes128_encrypt_block(buf, k);
      check("AES-128 block (FIPS-197)", buf, "69c4e0d86a7b0430d8cdb78070b4c55a", 16); }

    { uint8_t kk[16], nonce[16], p[64], c[64];
      H(kk, "2b7e151628aed2a6abf7158809cf4f3c");
      H(nonce, "f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
      H(p, "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51"
           "30c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710");
      memcpy(c, p, 64);
      aes128_ctr(c, 64, kk, nonce);
      check("AES-128-CTR (NIST SP800-38A F.5.1)", c,
        "874d6191b620e3261bef6864990db6ce9806f66b7970fdff8617187bb9fffdff"
        "5ae4df3edbd5d35e5b4f09020db03eab1e031dda2fbe03d1792170a0f3009cee", 64);
      aes128_ctr(c, 64, kk, nonce);
      if (memcmp(c, p, 64) != 0) { printf("  FAIL: AES-128-CTR round-trip\n"); g_fails++; }
      else printf("  ok: AES-128-CTR round-trip\n"); }

    { static uint8_t kk[16], nonce[16], big[200003], ref[200003], ctr[16];
      for (int i = 0; i < 16; i++) { kk[i] = (uint8_t)(i * 7 + 1); nonce[i] = (uint8_t)(i * 13 + 3); }
      for (size_t i = 0; i < sizeof big; i++) big[i] = (uint8_t)(i * 31 + 5);
      memcpy(ref, big, sizeof big);
      memcpy(ctr, nonce, 16);
      for (size_t off = 0; off < sizeof ref; off += 16) {
          uint8_t ks[16]; memcpy(ks, ctr, 16);
          aes128_encrypt_block(ks, kk);
          size_t n = sizeof ref - off < 16 ? sizeof ref - off : 16;
          for (size_t i = 0; i < n; i++) ref[off + i] ^= ks[i];
          for (int i = 15; i >= 0; i--) if (++ctr[i]) break;
      }
      aes128_ctr(big, sizeof big, kk, nonce);
      if (memcmp(big, ref, sizeof big) != 0) { printf("  FAIL: AES-128-CTR large-buffer (parallel path) vs naive oracle\n"); g_fails++; }
      else printf("  ok: AES-128-CTR large-buffer (parallel path) matches naive oracle (200003 bytes, non-multiple-of-16, multi-chunk)\n"); }

    { memset(k, 0, 16); memset(iv, 0, 12);
      aes128_gcm_encrypt(ct, tag, pt, 0, NULL, 0, k, iv);
      check("AES-GCM tag (TC1 empty)", tag, "58e2fccefa7e3061367f1d57a4e7455a", 16);
      memset(pt, 0, 16);
      aes128_gcm_encrypt(ct, tag, pt, 16, NULL, 0, k, iv);
      check("AES-GCM ct (TC2)", ct, "0388dace60b6a392f328c2b971b2fe78", 16);
      check("AES-GCM tag (TC2)", tag, "ab6e47d42cec13bdf53a67b21257bddf", 16);
      if (aes128_gcm_decrypt(dec, ct, 16, NULL, 0, tag, k, iv) != 0 || memcmp(dec, pt, 16) != 0) {
        printf("  FAIL: AES-GCM decrypt round-trip\n"); g_fails++; } else printf("  ok: AES-GCM decrypt round-trip\n"); }

    { uint8_t key[32], nonce[12], aad[12];
      H(key, "808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f");
      H(nonce, "070000004041424344454647"); H(aad, "50515253c0c1c2c3c4c5c6c7");
      const char *msg = "Ladies and Gentlemen of the class of '99: If I could offer you "
                        "only one tip for the future, sunscreen would be it.";
      size_t mlen = strlen(msg);
      chacha20poly1305_encrypt(ct, tag, (const uint8_t *)msg, mlen, aad, 12, key, nonce);
      check("ChaCha20-Poly1305 tag (RFC8439)", tag, "1ae10b594f09e26a7e902ecbd0600691", 16);
      if (chacha20poly1305_decrypt(dec, ct, mlen, aad, 12, tag, key, nonce) != 0 || memcmp(dec, msg, mlen) != 0) {
        printf("  FAIL: ChaCha20-Poly1305 decrypt round-trip\n"); g_fails++; } else printf("  ok: ChaCha20-Poly1305 decrypt round-trip\n");
      tag[0] ^= 1;
      if (chacha20poly1305_decrypt(dec, ct, mlen, aad, 12, tag, key, nonce) == 0) {
        printf("  FAIL: ChaCha20-Poly1305 accepted a forged tag\n"); g_fails++; } else printf("  ok: ChaCha20-Poly1305 rejects forged tag\n"); }

    { uint8_t scalar[32], point[32], q[32];
      H(scalar, "a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4");
      H(point,  "e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c");
      x25519(q, scalar, point);
      check("X25519 (RFC7748 5.2)", q, "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552", 32);
      uint8_t secret[32], pub[32];
      H(secret, "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
      x25519_base(pub, secret);
      check("X25519 base (RFC7748 6.1)", pub, "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a", 32); }

    { uint8_t pub[97], sig[300], h32[32], h48[48];
      sha256((const uint8_t *)ECDSA_MSG, strlen(ECDSA_MSG), h32);
      sha384((const uint8_t *)ECDSA_MSG, strlen(ECDSA_MSG), h48);
      int pl = H(pub, P256_PUB_HEX), sl = H(sig, P256_SIG_HEX);
      if (ecdsa_p256_verify_der(pub, pl, h32, sig, sl) == 0) printf("  ok: ECDSA P-256 verify\n");
      else { printf("  FAIL: ECDSA P-256 verify\n"); g_fails++; }
      sig[sl/2] ^= 1;
      if (ecdsa_p256_verify_der(pub, pl, h32, sig, sl) != 0) printf("  ok: ECDSA P-256 rejects tampered sig\n");
      else { printf("  FAIL: ECDSA P-256 accepted tampered sig\n"); g_fails++; }
      pl = H(pub, P384_PUB_HEX); sl = H(sig, P384_SIG_HEX);
      if (ecdsa_p384_verify_der(pub, pl, h48, sig, sl) == 0) printf("  ok: ECDSA P-384 verify\n");
      else { printf("  FAIL: ECDSA P-384 verify\n"); g_fails++; }
      sig[sl/2] ^= 1;
      if (ecdsa_p384_verify_der(pub, pl, h48, sig, sl) != 0) printf("  ok: ECDSA P-384 rejects tampered sig\n");
      else { printf("  FAIL: ECDSA P-384 accepted tampered sig\n"); g_fails++; } }
    two_curves_at_once();
    { uint8_t n[300], e[8], sig[300], h32[32];
      sha256((const uint8_t *)RSA_MSG, strlen(RSA_MSG), h32);
      int nl = H(n, RSA_N_HEX), el = H(e, RSA_E_HEX), sl = H(sig, RSA_SIG_HEX);
      if (rsa_pkcs1_sha256_verify(n, nl, e, el, sig, sl, h32) == 0) printf("  ok: RSA-2048 PKCS#1-SHA256 verify\n");
      else { printf("  FAIL: RSA-2048 verify\n"); g_fails++; }
      sig[sl/2] ^= 1;
      if (rsa_pkcs1_sha256_verify(n, nl, e, el, sig, sl, h32) != 0) printf("  ok: RSA-2048 rejects tampered sig\n");
      else { printf("  FAIL: RSA-2048 accepted tampered sig\n"); g_fails++; } }

    if (g_fails) { printf("FAIL: %d crypto KAT(s) mismatched\n", g_fails); return 1; }
    printf("PASS: all crypto KATs match (SHA-256/384/512, HMAC, HKDF, TLS1.3-KDF, AES, AES-GCM, ChaCha20-Poly1305, X25519, ECDSA P-256/384, RSA-2048)\n");
    return 0;
}
