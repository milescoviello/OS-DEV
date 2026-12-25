#include "record.h"
#include <font.c>
#include <fontext.c>

static uint8_t bytes[0x10000], emoji[0x1000];

int main(void) {
    fold(font_glyphs, sizeof font_glyphs);
    fold(font_ext, sizeof font_ext);
    for (uint32_t cp = 0; cp < sizeof bytes; cp++) bytes[cp] = font_cp_to_glyph(cp);
    for (uint32_t i = 0; i < sizeof emoji; i++) emoji[i] = font_cp_to_glyph(0x1F000 + i);
    fold(bytes, sizeof bytes);
    fold(emoji, sizeof emoji);
    record_fold("font");
    return 0;
}
