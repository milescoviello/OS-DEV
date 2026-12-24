use core::ffi::{c_int, c_ulong};

use font::Glyph;

use crate::export;

#[unsafe(no_mangle)]
static font_width: c_int = font::WIDTH as c_int;
#[unsafe(no_mangle)]
static font_height: c_int = font::HEIGHT as c_int;
#[unsafe(no_mangle)]
static font_glyphs: [Glyph; 128] = font::both_halves()[0];
#[unsafe(no_mangle)]
static font_ext: [Glyph; 128] = font::both_halves()[1];

export! {
    fn font_cp_to_glyph(cp: c_ulong) -> u8 {
        u32::try_from(cp).map_or(b'.', |code_point| font::byte(code_point).unwrap_or(0))
    }
}
