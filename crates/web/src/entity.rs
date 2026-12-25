const LONGEST: usize = 13;
const LARGEST: u32 = 0x10_FFFF;

const NAMED: [(&[u8], u8); 51] = [
    (b"amp", b'&'),
    (b"lt", b'<'),
    (b"gt", b'>'),
    (b"quot", b'"'),
    (b"apos", b'\''),
    (b"rsquo", b'\''),
    (b"lsquo", b'\''),
    (b"rdquo", b'"'),
    (b"ldquo", b'"'),
    (b"nbsp", b' '),
    (b"mdash", b'-'),
    (b"ndash", b'-'),
    (b"hellip", b'.'),
    (b"middot", b'*'),
    (b"bull", b'*'),
    (b"copy", b'c'),
    (b"reg", b'r'),
    (b"trade", b't'),
    (b"times", b'x'),
    (b"divide", b'/'),
    (b"deg", b'o'),
    (b"laquo", b'"'),
    (b"raquo", b'"'),
    (b"euro", b'E'),
    (b"rarr", b'>'),
    (b"rArr", b'>'),
    (b"larr", b'<'),
    (b"lArr", b'<'),
    (b"uarr", b'^'),
    (b"darr", b'v'),
    (b"harr", b'-'),
    (b"minus", b'-'),
    (b"le", b'<'),
    (b"ge", b'>'),
    (b"asymp", b'~'),
    (b"plusmn", b'+'),
    (b"prime", b'\''),
    (b"Prime", b'"'),
    (b"sect", b'S'),
    (b"para", b'P'),
    (b"dagger", b'+'),
    (b"Dagger", b'+'),
    (b"cent", b'c'),
    (b"pound", b'L'),
    (b"yen", b'Y'),
    (b"micro", b'u'),
    (b"frasl", b'/'),
    (b"lsaquo", b'<'),
    (b"rsaquo", b'>'),
    (b"sbquo", b','),
    (b"bdquo", b'"'),
];

pub fn ascii(code_point: u32) -> u8 {
    match code_point {
        32..127 => code_point as u8,
        0x2018..=0x201A => b'\'',
        0x201C..=0x201E | 0xAB | 0xBB => b'"',
        0x2013 | 0x2014 | 0x2212 => b'-',
        0x2026 => b'.',
        0x2022 | 0xB7 => b'*',
        0xA9 | 0xE7 => b'c',
        0xAE => b'r',
        0x2122 => b't',
        0xD7 => b'x',
        0xF7 => b'/',
        0xB0 | 0xF2..=0xF6 | 0xF8 => b'o',
        0x20AC | 0xC8..=0xCB => b'E',
        0x2192 | 0x21D2 | 0x2265 => b'>',
        0x2190 | 0x21D0 | 0x2264 => b'<',
        0x2191 => b'^',
        0x2193 => b'v',
        0x2248 => b'~',
        0xC0..=0xC6 => b'A',
        0xC7 => b'C',
        0xCC..=0xCF => b'I',
        0xD0 => b'D',
        0xD1 => b'N',
        0xD2..=0xD6 | 0xD8 => b'O',
        0xD9..=0xDC => b'U',
        0xDD => b'Y',
        0xDF => b's',
        0xE0..=0xE6 => b'a',
        0xE8..=0xEB => b'e',
        0xEC..=0xEF => b'i',
        0xF0 => b'd',
        0xF1 => b'n',
        0xF9..=0xFC => b'u',
        0xFD | 0xFF => b'y',
        _ => b' ',
    }
}

/// A byte that starts no valid sequence stands for itself, because old pages are often Latin-1.
pub fn utf8(text: &[u8]) -> (u32, usize) {
    let Some(&first) = text.first() else { return (0, 0) };
    let alone = (u32::from(first), 1);
    let (more, bits) = match first {
        0xC0..0xE0 => (1, first & 0x1F),
        0xE0..0xF0 => (2, first & 0x0F),
        0xF0..0xF8 => (3, first & 0x07),
        _ => return alone,
    };
    let Some(rest) = text.get(1..=more).filter(|rest| rest.iter().all(|byte| byte & 0xC0 == 0x80)) else {
        return alone;
    };
    (rest.iter().fold(u32::from(bits), |value, byte| value << 6 | u32::from(byte & 0x3F)), more + 1)
}

fn number(digits: &[u8], base: u32) -> Option<u32> {
    if digits.is_empty() {
        return None;
    }
    digits.iter().try_fold(0, |value, &digit| Some(LARGEST.min(value * base + char::from(digit).to_digit(base)?)))
}

pub fn decode(text: &[u8]) -> Option<(u8, usize)> {
    let end = text.iter().take(LONGEST).position(|&byte| byte == b';')?;
    let name = text[..end].strip_prefix(b"&")?;
    let byte = match name {
        [b'#', b'x' | b'X', digits @ ..] => ascii(number(digits, 16)?),
        [b'#', digits @ ..] => ascii(number(digits, 10)?),
        _ => NAMED.iter().find(|(known, _)| name == *known)?.1,
    };
    Some((byte, end + 1))
}
