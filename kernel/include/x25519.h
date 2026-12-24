#pragma once
#include <stdint.h>

int x25519(uint8_t *q, const uint8_t *scalar, const uint8_t *point);

int x25519_base(uint8_t *pub, const uint8_t *secret);
