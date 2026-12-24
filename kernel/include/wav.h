#pragma once
#include <stdint.h>

int wav_parse(const uint8_t *data, int len, int *channels, int *rate, int *bits,
              long *pcm_off, long *pcm_len);
