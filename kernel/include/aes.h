#pragma once
#include <stdint.h>
#include <stddef.h>

void aes128_ctr(uint8_t *data, size_t len, const uint8_t key[16], const uint8_t nonce[16]);
