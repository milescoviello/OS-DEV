pub const UP: u8 = 0x11;
pub const DOWN: u8 = 0x12;
pub const LEFT: u8 = 0x13;
pub const RIGHT: u8 = 0x14;
pub const PAGE_UP: u8 = 0x15;
pub const PAGE_DOWN: u8 = 0x16;
pub const HOME: u8 = 0x01;
pub const END: u8 = 0x05;
pub const DELETE: u8 = 0x04;
pub const BACK_TAB: u8 = 0x9B;
pub const F1_TO_F12: [u8; 12] = [0x1D, 0x0E, 0x18, 0x0F, 0x10, 0x17, 0x1E, 0x1A, 0x19, 0x0B, 0x0C, 0x1C];

const WITH_CONTROL: u8 = 0x80;

pub fn with_control(character: u8) -> u8 {
    if character.is_ascii_alphabetic() { WITH_CONTROL | character & 0x1F } else { character }
}
