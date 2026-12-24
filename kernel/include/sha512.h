#pragma once
#include <stdint.h>
#include <stddef.h>

void sha512(const uint8_t *msg, size_t len, uint8_t out[64]);
void sha384(const uint8_t *msg, size_t len, uint8_t out[48]);
