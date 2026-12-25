#pragma once
#include <stdint.h>

int  audio_init(void);
const char *audio_name(void);
void audio_selftest(void);

void audio_play(const int16_t *frames, int nframes);
int  audio_play_wav(const uint8_t *data, int len);
int  audio_play_wav_bg(const uint8_t *data, int len);
void audio_stop_bg(void);

int  audio_stream_write(const int16_t *frames, int nframes);
int  audio_stream_avail(void);
