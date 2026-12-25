use alloc::vec::Vec;
use core::ops::RangeInclusive;

use super::{at, from};

pub fn byte_set(text: &[u8], most: usize) -> (Vec<u8>, usize) {
    let mut set = Vec::new();
    let mut index = 0;
    while set.len() < most && !matches!(at(text, index), 0 | b' ') {
        let (first, last) = (text[index], at(text, index + 2));
        if at(text, index + 1) == b'-' && last >= first && !matches!(last, 0 | b' ') {
            set.extend((first..=last).take(most - set.len()));
            index += 3;
        } else {
            set.push(first);
            index += 1;
        }
    }
    (set, index)
}

pub fn is_selected(ranges: &[RangeInclusive<u32>], number: u32) -> bool {
    ranges.iter().any(|range| range.contains(&number))
}

fn is_blank(byte: &u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

fn skip_blanks(text: &[u8]) -> &[u8] {
    &text[text.iter().take_while(|byte| is_blank(byte)).count()..]
}

/// Millionths, so that numbers with a point are compared exactly.
pub fn sort_number(text: &[u8]) -> i64 {
    let text = skip_blanks(text);
    let is_negative = text.starts_with(b"-");
    let text = if matches!(text, [b'-' | b'+', ..]) { &text[1..] } else { text };
    let digits = |text: &[u8]| text.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let whole = digits(text);
    let add = |value: i64, byte: &u8| value.wrapping_mul(10).wrapping_add((byte - b'0').into());
    let mut value = text[..whole].iter().fold(0, add).wrapping_mul(1_000_000);
    if at(text, whole) == b'.' {
        let part = from(text, whole + 1);
        let part = &part[..digits(part).min(6)];
        value = value.wrapping_add(part.iter().fold(0, add) * 10_i64.pow(6 - part.len() as u32));
    }
    if is_negative { value.wrapping_neg() } else { value }
}

pub fn sort_field(line: &[u8], number: u32, separator: Option<u8>) -> &[u8] {
    let mut rest = line;
    for _ in 1..number {
        let skipped = if separator.is_some() { rest } else { skip_blanks(rest) };
        let is_end = |byte: &u8| separator.map_or_else(|| is_blank(byte), |separator| *byte == separator);
        let len = skipped.iter().take_while(|byte| !is_end(byte)).count();
        rest = from(skipped, len + usize::from(separator.is_some()));
    }
    if separator.is_some() { rest } else { skip_blanks(rest) }
}
