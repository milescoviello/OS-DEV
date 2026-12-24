#pragma once
#include <stdint.h>
#include <stddef.h>

int rsa_pubkey_parse(const uint8_t *der, size_t len,
                     const uint8_t **n, size_t *nl, const uint8_t **e, size_t *el);

int rsa_pkcs1_sha256_verify(const uint8_t *n, size_t nl, const uint8_t *e, size_t el,
                            const uint8_t *sig, size_t sl, const uint8_t hash[32]);

int rsa_pkcs1_sha384_verify(const uint8_t *n, size_t nl, const uint8_t *e, size_t el,
                            const uint8_t *sig, size_t sl, const uint8_t hash[48]);

int rsa_pss_sha256_verify(const uint8_t *n, size_t nl, const uint8_t *e, size_t el,
                          const uint8_t *sig, size_t sl, const uint8_t hash[32]);
