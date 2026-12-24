#pragma once

extern const int font_width;
extern const int font_height;
extern const unsigned char font_glyphs[128][16];
extern const unsigned char font_ext[128][16];
unsigned char font_cp_to_glyph(unsigned long cp);
static inline const unsigned char *font_row(unsigned char c) {
    return (c < 128) ? font_glyphs[c] : font_ext[c - 128];
}
