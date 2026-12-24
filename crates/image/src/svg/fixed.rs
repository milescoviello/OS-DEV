pub type Fixed = i32;

pub const SHIFT: u32 = 16;
pub const ONE: Fixed = 1 << SHIFT;
const LIMIT: Fixed = 16383 << SHIFT;
const MAX_FRACTION_DIGITS: usize = 6;

const SINES: [Fixed; 65] = [
    0, 6, 13, 19, 25, 31, 38, 44, 50, 56, 62, 68, 74, 80, 86, 92, 98, 104, 109, 115, 121, 126, 132, 137, 142, 147, 152,
    157, 162, 167, 172, 177, 181, 185, 190, 194, 198, 202, 206, 209, 213, 216, 220, 223, 226, 229, 231, 234, 237, 239,
    241, 243, 245, 247, 248, 250, 251, 252, 253, 254, 255, 255, 256, 256, 256,
];

pub fn limited(value: i64) -> Fixed {
    value.clamp(i64::from(-LIMIT), i64::from(LIMIT)) as Fixed
}

pub fn add(a: Fixed, b: Fixed) -> Fixed {
    limited(i64::from(a) + i64::from(b))
}

fn product(a: Fixed, b: Fixed) -> i64 {
    (i64::from(a) * i64::from(b)) >> SHIFT
}

pub fn mul(a: Fixed, b: Fixed) -> Fixed {
    limited(product(a, b))
}

pub fn mul_unlimited(a: Fixed, b: Fixed) -> Fixed {
    product(a, b) as Fixed
}

pub fn reflect(centre: Fixed, point: Fixed) -> Fixed {
    limited(2 * i64::from(centre) - i64::from(point))
}

pub fn sine_and_cosine(turn_256: i32) -> (Fixed, Fixed) {
    let step = (turn_256 & 63) as usize;
    let (up, down) = (SINES[step] << 8, SINES[64 - step] << 8);
    match turn_256 >> 6 & 3 {
        0 => (up, down),
        1 => (down, -up),
        2 => (-up, -down),
        _ => (-down, up),
    }
}

pub fn sine_and_cosine_of_degrees(degrees: Fixed) -> (Fixed, Fixed) {
    sine_and_cosine((degrees >> SHIFT).rem_euclid(360) * 256 / 360)
}

pub fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

pub fn skip_separators(text: &mut &[u8]) {
    let count = text.iter().take_while(|&&byte| is_space(byte) || byte == b',').count();
    *text = &text[count..];
}

fn sign(text: &mut &[u8]) -> bool {
    let sign = text.first().filter(|&byte| b"+-".contains(byte)).copied();
    *text = &text[usize::from(sign.is_some())..];
    sign == Some(b'-')
}

fn digits<'a>(text: &mut &'a [u8]) -> &'a [u8] {
    let (digits, rest) = text.split_at(text.iter().take_while(|byte| byte.is_ascii_digit()).count());
    *text = rest;
    digits
}

fn exponent(text: &mut &[u8]) -> i32 {
    let mut rest = &text[1..];
    let negative = sign(&mut rest);
    let digits = digits(&mut rest);
    if digits.is_empty() {
        return 0;
    }
    *text = rest;
    let value =
        digits.iter().fold(0, |value, digit| if value < 30 { value * 10 + i32::from(digit - b'0') } else { value });
    if negative { -value } else { value }
}

pub fn number(text: &mut &[u8]) -> Fixed {
    skip_separators(text);
    let negative = sign(text);
    let whole = digits(text);
    let mut fraction: &[u8] = &[];
    if text.first() == Some(&b'.') {
        *text = &text[1..];
        fraction = digits(text);
    }
    if whole.is_empty() && fraction.is_empty() {
        return 0;
    }
    let mut exponent = if matches!(text.first(), Some(b'e' | b'E')) { exponent(text) } else { 0 };

    let append = |value: i64, digit: &u8| value * 10 + i64::from(digit - b'0');
    let whole = whole.iter().fold(0, |value, digit| if value < 100_000_000 { append(value, digit) } else { value });
    let fraction = &fraction[..fraction.len().min(MAX_FRACTION_DIGITS)];
    let mut divisor = 10_i64.pow(fraction.len() as u32);
    let mut value = whole * divisor + fraction.iter().fold(0, append);
    while exponent > 0 {
        exponent -= 1;
        if value < 1 << 40 {
            value *= 10;
        } else if divisor > 1 {
            divisor /= 10;
        } else {
            value = 1 << 30;
        }
    }
    while exponent < 0 {
        exponent += 1;
        if divisor < 1 << 40 {
            divisor *= 10;
        } else {
            value /= 10;
        }
    }
    let value = (value.min(1 << 46) << SHIFT) / divisor;
    limited(if negative { -value } else { value })
}

pub fn whole_number(mut text: &[u8]) -> Fixed {
    number(&mut text)
}
