use web::css::property;
use web::text::{is_blank, trim};

const EM: i32 = 16;
const MOST_SPACE: i32 = 120;
const MOST_LENGTH: i32 = 4000;

#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    pub width: i32,
    pub height: i32,
}

pub fn is(value: &[u8], word: &[u8]) -> bool {
    value.eq_ignore_ascii_case(word)
}

pub fn is_any(value: &[u8], words: &[&[u8]]) -> bool {
    words.iter().any(|word| is(value, word))
}

pub fn starts(value: &[u8], word: &[u8]) -> bool {
    value.get(..word.len()).is_some_and(|start| is(start, word))
}

pub fn contains(value: &[u8], word: &[u8]) -> bool {
    value.windows(word.len()).any(|window| is(window, word))
}

pub fn first<'a>(style: &'a [u8], names: &[&[u8]]) -> Option<&'a [u8]> {
    names.iter().find_map(|name| property(style, name))
}

pub fn words(value: &[u8]) -> impl Iterator<Item = &[u8]> {
    value.split(|&byte| is_blank(byte)).filter(|word| !word.is_empty())
}

fn skip_digits(text: &[u8]) -> &[u8] {
    &text[text.iter().take_while(|byte| byte.is_ascii_digit()).count()..]
}

pub fn number(text: &[u8]) -> Option<(i32, &[u8])> {
    let rest = skip_digits(text);
    let digits = &text[..text.len() - rest.len()];
    let add = |value: i32, byte: &u8| value.saturating_mul(10).saturating_add(i32::from(byte - b'0'));
    (!digits.is_empty()).then(|| (digits.iter().fold(0, add), rest))
}

fn without_fraction(text: &[u8]) -> &[u8] {
    text.strip_prefix(b".").map_or(text, skip_digits)
}

impl Viewport {
    fn pixels(self, number: i32, unit: &[u8]) -> i32 {
        if starts(unit, b"vw") {
            number.saturating_mul(self.width) / 100
        } else if starts(unit, b"vh") {
            number.saturating_mul(self.height) / 100
        } else if starts(unit, b"rem") || starts(unit, b"em") {
            number.saturating_mul(EM)
        } else {
            number
        }
    }

    pub fn space(self, value: &[u8]) -> i32 {
        let Some((number, rest)) = number(trim(value)) else { return 0 };
        self.pixels(number, without_fraction(rest)).min(MOST_SPACE)
    }

    pub fn side_space(self, value: &[u8]) -> i32 {
        let count = words(value).take(4).count();
        let left = match count {
            4 => 3,
            2 | 3 => 1,
            _ => 0,
        };
        words(value).nth(left).map_or(0, |word| self.space(word))
    }

    pub fn length(self, style: &[u8], name: &[u8]) -> i32 {
        let Some((number, unit)) = property(style, name).and_then(|value| number(trim(value))) else { return 0 };
        if unit.starts_with(b"%") { 0 } else { self.pixels(number, unit).min(MOST_LENGTH) }
    }
}

pub fn line_height(value: &[u8]) -> i32 {
    let value = trim(value);
    let Some((number, rest)) = number(value) else { return 0 };
    let tenths = match rest {
        [b'.', digit @ b'0'..=b'9', ..] => i32::from(digit - b'0'),
        _ => 0,
    };
    let unit = without_fraction(rest);
    let number = number.min(MOST_LENGTH);
    let pixels = if unit.is_empty() || starts(unit, b"em") || starts(unit, b"rem") {
        number * EM + (tenths * EM + 5) / 10
    } else if unit.starts_with(b"%") {
        (number * EM + 50) / 100
    } else {
        number
    };
    pixels.clamp(8, 120)
}

fn text_scale(value: &[u8]) -> u8 {
    let Some((number, rest)) = number(value) else {
        return match value {
            _ if is_any(value, &[b"large", b"larger"]) => 2,
            _ if is_any(value, &[b"x-large", b"xx-large"]) => 3,
            _ => 0,
        };
    };
    let unit = without_fraction(rest);
    let (large, huge) = if unit.starts_with(b"%") {
        (119, 175)
    } else if starts(unit, b"em") || starts(unit, b"rem") {
        (1, 2)
    } else {
        (19, 28)
    };
    match number {
        _ if number >= huge => 3,
        _ if number >= large => 2,
        _ => 0,
    }
}

pub fn font_scale(style: &[u8]) -> u8 {
    if let Some(value) = property(style, b"font-size") {
        return text_scale(value);
    }
    let Some(value) = property(style, b"font") else { return 0 };
    let starts_number = |&at: &usize| value[at].is_ascii_digit() && !(at > 0 && value[at - 1].is_ascii_digit());
    let has_unit = |&at: &usize| {
        let unit = without_fraction(skip_digits(&value[at..])).first();
        unit.is_some_and(|byte| *byte == b'%' || byte.is_ascii_alphabetic())
    };
    let at = (0..value.len()).filter(starts_number).find(has_unit);
    at.map_or(0, |at| text_scale(&value[at..]))
}
