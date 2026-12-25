// with: wav
#include "record.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "audio.c"

static int g_frames;

void *kmalloc(size_t size) { return malloc(size); }
void kfree(void *memory) { free(memory); }
uint64_t timer_ticks(void) { return 0; }
int hda_init(void) { return 0; }
void hda_play(const int16_t *frames, int count) {
    g_frames = count;
    for (int i = 0; i < count * 2; i++) fold_number(frames[i]);
}
void hda_stream_start(void) {}
void hda_stream_stop(void) {}
int hda_stream_write(const int16_t *frames, int count) { return count; }
int hda_stream_avail(void) { return 0; }
void hda_pump(void) {}
int ac97_init(void) { return -1; }
void ac97_play(const int16_t *frames, int count) {}
void ac97_stream_start(void) {}
void ac97_stream_stop(void) {}
int ac97_stream_write(const int16_t *frames, int count) { return 0; }
int ac97_stream_avail(void) { return 0; }
void ac97_pump(void) {}

static void put32(uint8_t *at, uint32_t value) { memcpy(at, &value, 4); }

int main(void) {
    static uint8_t file[44 + 512];
    audio_init();
    rng_seed(47);
    for (int i = 0; i < 3000; i++) {
        uint32_t len = rng_below(513), rates[] = { 8000, 11025, 22050, 44100, 48000, 96000, 1 + rng_below(200000) };
        memcpy(file, "RIFF....WAVEfmt \20\0\0\0\1\0", 22);
        file[22] = (uint8_t)(1 + rng_below(2));
        file[23] = 0;
        put32(file + 24, rates[rng_below(7)]);
        put32(file + 28, 0);
        memcpy(file + 32, "\4\0\20\0data", 8);
        put32(file + 40, len);
        for (uint32_t k = 0; k < len; k++) file[44 + k] = (uint8_t)rng_next();
        g_frames = 0;
        audio_play_wav(file, (int)(44 + len));
        fold_number(g_frames);
    }
    record_fold("sounds at 48 kHz");
    return 0;
}
