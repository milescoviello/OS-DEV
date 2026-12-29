pub const HOME: u8 = 0x01;
pub const DELETE: u8 = 0x04;
pub const END: u8 = 0x05;
pub const BACKSPACE: u8 = 8;
pub const UP: u8 = 0x11;
pub const DOWN: u8 = 0x12;
pub const LEFT: u8 = 0x13;
pub const RIGHT: u8 = 0x14;
pub const PAGE_UP: u8 = 0x15;
pub const PAGE_DOWN: u8 = 0x16;
pub const ESCAPE: u8 = 27;
pub const RUBOUT: u8 = 0x7F;
pub const BACK_TAB: u8 = 0x9B;
pub const F1: u8 = 0x1D;
pub const F2: u8 = 0x0E;
pub const F3: u8 = 0x18;
pub const F4: u8 = 0x0F;
pub const F5: u8 = 0x10;
pub const F6: u8 = 0x17;
pub const F7: u8 = 0x1E;
pub const F8: u8 = 0x1A;
pub const F9: u8 = 0x19;
const F10: u8 = 0x0B;
const F11: u8 = 0x0C;
pub const F12: u8 = 0x1C;

pub mod ps2 {
    pub const ONE: u8 = 0x02;
    pub const TAB: u8 = 0x0F;
    pub const E: u8 = 0x12;
    pub const ENTER: u8 = 0x1C;
    pub const B: u8 = 0x30;
    pub const CONTROL: u8 = 0x1D;
    pub const LEFT_SHIFT: u8 = 0x2A;
    pub const RIGHT_SHIFT: u8 = 0x36;
    pub const ALT: u8 = 0x38;
    pub const F4: u8 = 0x3E;
    pub const UP: u8 = 0x48;
    pub const LEFT: u8 = 0x4B;
    pub const RIGHT: u8 = 0x4D;
    pub const DOWN: u8 = 0x50;
    pub const SUPER: u8 = 0x5B;
}

/// The codes of a PC keyboard up to F12 are Linux's own. Those of keys that came later have a mark and got others.
pub fn linux_code_of_event(event: u16) -> Option<u8> {
    const HAS_MARK: u16 = 0x200;
    const LAST_WITHOUT_MARK: u8 = 0x58;
    let code = (event & 0x7F) as u8;
    if event & HAS_MARK == 0 {
        return (1..=LAST_WITHOUT_MARK).contains(&code).then_some(code);
    }
    Some(match code {
        0x1C => 96,
        0x1D => 97,
        0x35 => 98,
        0x38 => 100,
        0x47..=0x49 => code - 0x47 + 102,
        0x4B => 105,
        0x4D => 106,
        0x4F..=0x53 => code - 0x4F + 107,
        0x5B..=0x5D => code - 0x5B + 125,
        _ => return None,
    })
}

pub mod linux {
    pub const CONTROL: u8 = 29;
    pub const SHIFT: u8 = 42;
    pub const ALT: u8 = 56;
    pub const SUPER: u8 = 125;
}

const WRITING: [(u8, &[u8], &[u8]); 5] = [
    (2, b"1234567890-=", b"!@#$%^&*()_+"),
    (16, b"qwertyuiop[]", b"QWERTYUIOP{}"),
    (30, b"asdfghjkl;'`", b"ASDFGHJKL:\"~"),
    (43, b"\\zxcvbnm,./", b"|ZXCVBNM<>?"),
    (57, b" ", b""),
];

pub fn linux_code(key: u8) -> Option<(u8, bool)> {
    let find = |character: u8| {
        WRITING.into_iter().find_map(|(first, plain, shifted)| {
            let at = |keys: &[u8]| keys.iter().position(|&key| key == character).map(|index| first + index as u8);
            at(plain).map(|code| (code, false)).or_else(|| at(shifted).map(|code| (code, true)))
        })
    };
    let code = match key {
        b'\n' | b'\r' => 28,
        ESCAPE => 1,
        BACKSPACE | RUBOUT => 14,
        b'\t' => 15,
        0x81..=0x9A => return find(key - 0x81 + b'a'),
        UP => 103,
        DOWN => 108,
        LEFT => 105,
        RIGHT => 106,
        HOME => 102,
        END => 107,
        PAGE_UP => 104,
        PAGE_DOWN => 109,
        DELETE => 111,
        F1 => 59,
        F2 => 60,
        F3 => 61,
        F4 => 62,
        F5 => 63,
        F6 => 64,
        F7 => 65,
        F8 => 66,
        F9 => 67,
        F10 => 68,
        F11 => 87,
        F12 => 88,
        _ => return find(key),
    };
    Some((code, false))
}
