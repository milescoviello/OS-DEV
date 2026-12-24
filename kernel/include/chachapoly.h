#pragma once
#include <stdint.h>
#include <stddef.h>

void chacha20poly1305_encrypt(uint8_t *out, uint8_t tag[16],
                              const uint8_t *in, size_t len,
                              const uint8_t *aad, size_t aadlen,
                              const uint8_t key[32], const uint8_t nonce[12]);

int chacha20poly1305_decrypt(uint8_t *out, const uint8_t *in, size_t len,
                             const uint8_t *aad, size_t aadlen, const uint8_t tag[16],
                             const uint8_t key[32], const uint8_t nonce[12]);

void chacha20_keystream(uint8_t *out, size_t len, const uint8_t key[32],
                        uint32_t counter, const uint8_t nonce[12]);
