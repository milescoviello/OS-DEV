/* speaker.h — PC speaker (square-wave tones via PIT channel 2). */
#pragma once
#include <stdint.h>

void beep(uint32_t hz, uint32_t ms);   /* tone for ms, then silence */
void speaker_chime(void);              /* a short startup arpeggio */
