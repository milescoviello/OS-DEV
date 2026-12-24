use super::property;
use crate::color;
use crate::text::is_blank;

const DEFAULT_COLOR: u32 = 0x66_6666;
const SIDES: [&[u8]; 5] = [b"border", b"border-top", b"border-right", b"border-bottom", b"border-left"];
const ALL_SIDES: u8 = 0b1111;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Border {
    pub width: u8,
    pub sides: u8,
    pub color: u32,
}

fn leading_number(text: &[u8]) -> Option<(i32, &[u8])> {
    let digits = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let value = |value: i32, digit: &u8| value.wrapping_mul(10).wrapping_add(i32::from(digit - b'0'));
    (digits > 0).then(|| (text[..digits].iter().fold(0, value), &text[digits..]))
}

pub fn border(style: &[u8]) -> Option<Border> {
    let values = SIDES.map(|name| property(style, name));
    let value = values.iter().find_map(|value| *value)?;
    let sides = (0..4).filter(|&side| values[side + 1].is_some()).fold(0, |sides, side| sides | 1 << side);
    let sides = if values[0].is_some() { ALL_SIDES } else { sides };

    let words = || value.split(|&byte| is_blank(byte)).filter(|word| !word.is_empty());
    let hides = |word: &[u8]| matches!(word, b"none" | b"hidden") || matches!(leading_number(word), Some((0, _)));
    if words().any(hides) {
        return None;
    }
    let width = (0..value.len()).find_map(|at| {
        let (width, rest) = leading_number(&value[at..])?;
        rest.starts_with(b"p").then_some(width)
    });
    let color = words().find_map(|word| color::parse(word).or_else(|| word.starts_with(b"#").then_some(0)));
    Some(Border { width: width.unwrap_or(1).clamp(1, 15) as u8, sides, color: color.unwrap_or(DEFAULT_COLOR) })
}
