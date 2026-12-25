#pragma once
#include <stdint.h>
#include <stddef.h>

void chacha20_keystream(uint8_t *out, size_t len, const uint8_t key[32],
                        uint32_t counter, const uint8_t nonce[12]);
