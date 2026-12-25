#pragma once
#include <stdint.h>

int  cas_store(const void *data, uint32_t len, uint8_t out_hash[32]);

long cas_fetch(const uint8_t hash[32], void *out, uint32_t max);

int  cas_format(char *out, int max);
