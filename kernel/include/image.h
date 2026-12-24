#pragma once
#include <stdint.h>

uint8_t *decode_image(const uint8_t *data, int len, int *ow, int *oh);
