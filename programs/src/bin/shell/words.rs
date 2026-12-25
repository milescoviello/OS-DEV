use alloc::vec::Vec;

use shell::quote::unmarked;
use ulib::system::ARGUMENT_SEPARATOR;

#[derive(Clone, Copy)]
pub struct Words<'a>(pub &'a [u8]);

pub fn trim_start(text: &[u8]) -> &[u8] {
    &text[text.iter().take_while(|&&byte| byte == b' ').count()..]
}

pub fn trim_end(text: &[u8]) -> &[u8] {
    &text[..text.len() - text.iter().rev().take_while(|&&byte| byte == b' ').count()]
}

pub fn lines(text: &[u8]) -> impl DoubleEndedIterator<Item = &[u8]> {
    let whole = text.strip_suffix(b"\n").unwrap_or(text);
    let count = if text.is_empty() { 0 } else { usize::MAX };
    (count > 0).then(|| whole.split(|&byte| byte == b'\n')).into_iter().flatten()
}

impl<'a> Words<'a> {
    pub fn rest(&mut self) -> &'a [u8] {
        self.0 = trim_start(self.0);
        self.0
    }

    pub fn is_empty(&mut self) -> bool {
        self.rest().is_empty()
    }

    pub fn marked(&mut self) -> Option<&'a [u8]> {
        let rest = self.rest();
        let (word, rest) = rest.split_at(rest.iter().position(|&byte| byte == b' ').unwrap_or(rest.len()));
        self.0 = rest;
        (!word.is_empty()).then_some(word)
    }

    pub fn next(&mut self) -> Option<Vec<u8>> {
        self.marked().map(unmarked)
    }

    pub fn joined_arguments(&mut self) -> Vec<u8> {
        core::iter::from_fn(|| self.next()).collect::<Vec<_>>().join(&ARGUMENT_SEPARATOR)
    }

    pub fn take(&mut self, start: &[u8]) -> bool {
        let rest = self.rest();
        let is_next = rest.starts_with(start);
        self.0 = &rest[if is_next { start.len() } else { 0 }..];
        is_next
    }

    pub fn digits(&mut self) -> Option<i64> {
        let rest = self.rest();
        let len = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
        let add = |value: i64, byte: &u8| value.saturating_mul(10).saturating_add((byte - b'0').into());
        self.0 = &rest[len..];
        (len > 0).then(|| rest[..len].iter().fold(0, add))
    }

    pub fn number(&mut self) -> Option<i64> {
        let before = *self;
        let is_negative = self.take(b"-");
        let is_joined = !is_negative || self.0.first().is_some_and(u8::is_ascii_digit);
        let value = if is_joined { self.digits() } else { None };
        if value.is_none() {
            *self = before;
        }
        value.map(|value| if is_negative { -value } else { value })
    }

    pub fn flags(&mut self, known: &[u8]) -> Vec<u8> {
        let mut flags = Vec::new();
        loop {
            let before = *self;
            match self.marked() {
                Some([b'-', letters @ ..])
                    if !letters.is_empty() && letters.iter().all(|flag| known.contains(flag)) =>
                {
                    flags.extend_from_slice(letters);
                }
                _ => {
                    *self = before;
                    return flags;
                }
            }
        }
    }
}
