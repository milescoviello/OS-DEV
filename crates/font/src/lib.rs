#![no_std]
#![forbid(unsafe_code)]

mod ascii;
pub mod letters;
mod symbols;

pub const WIDTH: usize = 8;
pub const HEIGHT: usize = 16;

pub type Glyph = [u8; HEIGHT];

const fn rows(bits: u128) -> Glyph {
    bits.to_be_bytes()
}

pub fn glyph(byte: u8) -> &'static Glyph {
    let symbol = usize::from(byte & 0x7F);
    if byte.is_ascii() { &ascii::ASCII[symbol] } else { symbols::SYMBOLS.get(symbol).unwrap_or(&[0; HEIGHT]) }
}

pub fn byte(code_point: u32) -> Option<u8> {
    if code_point < 0x80 { Some(code_point as u8) } else { symbols::symbol(code_point) }
}

pub const fn both_halves() -> [[Glyph; 128]; 2] {
    let mut symbols = [[0; HEIGHT]; 128];
    symbols.split_at_mut(symbols::SYMBOLS.len()).0.copy_from_slice(&symbols::SYMBOLS);
    [ascii::ASCII, symbols]
}
