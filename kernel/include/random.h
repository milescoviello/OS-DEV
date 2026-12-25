#pragma once
#include <stddef.h>
#include <stdint.h>

void random_init(void);
int  random_bytes(void *buf, size_t len);
int  random_has_hw(void);
