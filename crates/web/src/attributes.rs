use crate::text::{count, starts_with};

const LARGEST: i32 = 8192;

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b'\x0C')
}

fn after<'a>(tag: &'a [u8], name: &[u8]) -> impl Iterator<Item = &'a [u8]> {
    (0..tag.len())
        .filter(move |&at| at == 0 || is_space(tag[at - 1]))
        .filter(move |&at| starts_with(&tag[at..], name))
        .map(move |at| &tag[at + name.len()..])
}

pub fn find<'a>(tag: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    after(tag, name).find_map(|rest| {
        let value = rest[count(rest, is_space)..].strip_prefix(b"=")?;
        let value = &value[count(value, is_space)..];
        Some(match value.split_first() {
            Some((quote @ (b'"' | b'\''), quoted)) => &quoted[..count(quoted, |byte| byte != *quote)],
            _ => &value[..count(value, |byte| !is_space(byte) && byte != b'>')],
        })
    })
}

pub fn has(tag: &[u8], name: &[u8]) -> bool {
    after(tag, name).any(|rest| rest.first().is_none_or(|&byte| is_space(byte) || b"=>/".contains(&byte)))
}

pub fn number(tag: &[u8], name: &[u8]) -> i32 {
    let digits = find(tag, name).unwrap_or_default().iter().take_while(|byte| byte.is_ascii_digit());
    digits.fold(0, |value, digit| LARGEST.min(value * 10 + i32::from(digit - b'0')))
}
