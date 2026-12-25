use alloc::borrow::Cow;
use alloc::vec::Vec;

use super::arithmetic::{self, number};
use super::format::push_number;
use super::pattern::matches_name;
use super::{at, from, name_len};

pub trait Variables {
    fn get(&self, name: &[u8]) -> Option<&[u8]>;
    fn set(&mut self, name: &[u8], value: &[u8]);
    fn last_status(&self) -> u32;
}

struct Expansion<'a, V> {
    text: &'a [u8],
    index: usize,
    out: Vec<u8>,
    variables: &'a mut V,
}

fn slice(value: &[u8], start: i64, len: Option<i64>) -> &[u8] {
    let whole = value.len() as i64;
    let start = if start < 0 { whole.checked_add(start).filter(|&start| start >= 0) } else { Some(start) };
    let start = start.unwrap_or(whole).min(whole);
    let end = match len {
        None => whole,
        Some(len) if len >= 0 => start.saturating_add(len).min(whole),
        Some(len) => whole.saturating_add(len),
    };
    &value[start as usize..end.max(start) as usize]
}

fn without_start<'a>(value: &'a [u8], pattern: &[u8], is_longest: bool) -> &'a [u8] {
    let mut fits = (0..=value.len()).filter(|&len| matches_name(pattern, &value[..len]));
    let len = if is_longest { fits.next_back() } else { fits.next() };
    &value[len.unwrap_or(0)..]
}

fn without_end<'a>(value: &'a [u8], pattern: &[u8], is_longest: bool) -> &'a [u8] {
    let mut fits = (0..=value.len()).filter(|&start| matches_name(pattern, &value[start..]));
    let start = if is_longest { fits.next() } else { fits.next_back() };
    &value[..start.unwrap_or(value.len())]
}

fn replace(value: &[u8], pattern: &[u8], replacement: &[u8], is_everywhere: bool) -> Vec<u8> {
    if pattern.is_empty() {
        return value.to_vec();
    }
    let mut out = Vec::new();
    let (mut index, mut is_done) = (0, false);
    while let Some(&byte) = value.get(index) {
        let rest = &value[index..];
        let longest = (0..=rest.len()).rev().find(|&len| matches_name(pattern, &rest[..len]));
        let found = longest.filter(|_| is_everywhere || !is_done);
        if found.is_some() {
            out.extend_from_slice(replacement);
            is_done = true;
        }
        let len = found.unwrap_or(0);
        if len == 0 {
            out.push(byte);
        }
        index += len.max(1);
    }
    out
}

fn change_case(value: &[u8], pattern: &[u8], operator: u8, is_everywhere: bool) -> Vec<u8> {
    let change = |(index, &byte): (usize, &u8)| {
        let is_wanted = (is_everywhere || index == 0) && (pattern.is_empty() || matches_name(pattern, &[byte]));
        match operator {
            _ if !is_wanted => byte,
            b'^' => byte.to_ascii_uppercase(),
            _ => byte.to_ascii_lowercase(),
        }
    };
    value.iter().enumerate().map(change).collect()
}

impl<V: Variables> Expansion<'_, V> {
    fn next(&self, ahead: usize) -> u8 {
        at(self.text, self.index + ahead)
    }

    fn take_byte(&mut self, byte: u8) {
        self.index += usize::from(self.next(0) == byte);
    }

    fn take_name(&mut self) -> Vec<u8> {
        let rest = from(self.text, self.index);
        let name = rest[..name_len(rest)].to_vec();
        self.index += name.len();
        name
    }

    fn take_until(&mut self, ends: &[u8]) -> Vec<u8> {
        let rest = from(self.text, self.index);
        let len = rest.iter().position(|byte| ends.contains(byte)).unwrap_or(rest.len());
        self.index += len;
        rest[..len].to_vec()
    }

    /// `\` keeps the next byte from ending the text.
    fn take_escaped_until(&mut self, ends: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = self.next(0);
            if byte == 0 || ends.contains(&byte) {
                return out;
            }
            let is_escaped = byte == b'\\' && self.next(1) != 0;
            self.index += usize::from(is_escaped);
            out.push(self.next(0));
            self.index += 1;
        }
    }

    fn take_number(&mut self) -> i64 {
        let skip = |expansion: &mut Self| {
            while expansion.next(0) == b' ' {
                expansion.index += 1;
            }
        };
        skip(self);
        let is_negative = self.next(0) == b'-';
        self.index += usize::from(matches!(self.next(0), b'-' | b'+'));
        let mut value = 0_i64;
        while self.next(0).is_ascii_digit() {
            value = value.wrapping_mul(10).wrapping_add((self.next(0) - b'0').into());
            self.index += 1;
        }
        skip(self);
        if is_negative { value.wrapping_neg() } else { value }
    }

    fn add_value(&mut self, name: &[u8]) {
        let value = self.variables.get(name).unwrap_or_default();
        self.out.extend_from_slice(value);
    }

    fn arithmetic(&mut self) {
        self.index += 3;
        let variables = &*self.variables;
        let find = |name: &[u8]| variables.get(name).map_or(0, number);
        let (value, len) = arithmetic::evaluate(from(self.text, self.index), &find);
        self.index += len;
        while matches!(self.next(0), b' ' | b'\t') {
            self.index += 1;
        }
        self.take_byte(b')');
        self.take_byte(b')');
        push_number(&mut self.out, value);
    }

    fn length(&mut self) {
        let name = self.take_name();
        if name.is_empty() {
            self.add_value(b"#");
        } else {
            let len = self.variables.get(&name).map_or(0, <[u8]>::len);
            push_number(&mut self.out, len as i64);
        }
    }

    fn indirect(&mut self) {
        let name = self.take_name();
        let target = self.variables.get(&name).filter(|target| !target.is_empty()).map(<[u8]>::to_vec);
        if let Some(target) = target {
            self.add_value(&target);
        }
    }

    /// `-`, `+` and `=`, which a `:` before them makes treat an empty value like none.
    fn other_value(&mut self, name: &[u8]) {
        let has_colon = self.next(0) == b':';
        let operator = self.next(usize::from(has_colon));
        self.index += 1 + usize::from(has_colon);
        let word = self.take_until(b"}");
        let value = self.variables.get(name).filter(|value| !(has_colon && value.is_empty())).map(<[u8]>::to_vec);
        match (operator, value) {
            (b'+', Some(_)) => self.out.extend_from_slice(&word),
            (b'+', None) => {}
            (_, Some(value)) => self.out.extend_from_slice(&value),
            (_, None) => {
                if operator == b'=' {
                    self.variables.set(name, &word);
                }
                self.out.extend_from_slice(&word);
            }
        }
    }

    fn changed_value(&mut self, value: &[u8]) {
        let operator = self.next(0);
        self.index += 1;
        let is_double = operator != b':' && self.next(0) == operator;
        self.index += usize::from(is_double);
        let changed = match operator {
            b':' => {
                let start = self.take_number();
                let has_len = self.next(0) == b':';
                self.index += usize::from(has_len);
                let len = has_len.then(|| self.take_number());
                self.take_until(b"}");
                slice(value, start, len).to_vec()
            }
            b'#' | b'%' => {
                let pattern = self.take_until(b"}");
                let cut = if operator == b'#' { without_start } else { without_end };
                cut(value, &pattern, is_double).to_vec()
            }
            b'/' => {
                let pattern = self.take_escaped_until(b"}/");
                self.take_byte(b'/');
                let replacement = self.take_escaped_until(b"}");
                replace(value, &pattern, &replacement, is_double)
            }
            _ => {
                let pattern = self.take_until(b"}");
                change_case(value, &pattern, operator, is_double)
            }
        };
        self.out.extend_from_slice(&changed);
    }

    fn in_braces(&mut self) {
        self.index += 2;
        match self.next(0) {
            b'#' => {
                self.index += 1;
                self.length();
            }
            b'!' => {
                self.index += 1;
                self.indirect();
            }
            _ => {
                let name = self.take_name();
                match [self.next(0), self.next(1)] {
                    [b':', b'-' | b'+'] | [b'-' | b'+', _] => self.other_value(&name),
                    [b':', b'='] | [b'=', _] if !name.is_empty() => self.other_value(&name),
                    [b':', b'0'..=b'9' | b' '] | [b'#' | b'%' | b'/' | b'^' | b',', _] if !name.is_empty() => {
                        let value = self.variables.get(&name).unwrap_or_default().to_vec();
                        self.changed_value(&value);
                    }
                    _ => self.add_value(&name),
                }
            }
        }
        self.take_byte(b'}');
    }

    fn run(&mut self) {
        while self.index < self.text.len() {
            match [self.next(0), self.next(1), self.next(2)] {
                [b'$', b'(', b'('] => self.arithmetic(),
                [b'$', b'?', _] => {
                    push_number(&mut self.out, self.variables.last_status().into());
                    self.index += 2;
                }
                [b'$', name @ (b'#' | b'@' | b'*'), _] => {
                    self.add_value(if name == b'#' { b"#" } else { b"@" });
                    self.index += 2;
                }
                [b'$', b'{', _] => self.in_braces(),
                [b'$', ..] => {
                    self.index += 1;
                    let name = self.take_name();
                    self.add_value(&name);
                }
                [byte, ..] => {
                    self.out.push(byte);
                    self.index += 1;
                }
            }
        }
    }
}

pub fn expand_variables<'a>(text: &'a [u8], variables: &mut impl Variables) -> Cow<'a, [u8]> {
    if !text.contains(&b'$') {
        return Cow::Borrowed(text);
    }
    let mut expansion = Expansion { text, index: 0, out: Vec::new(), variables };
    expansion.run();
    Cow::Owned(expansion.out)
}

/// The home directory is `/`.
pub fn expand_home(text: &[u8]) -> Cow<'_, [u8]> {
    if !text.contains(&b'~') {
        return Cow::Borrowed(text);
    }
    let mut out = Vec::new();
    let (mut index, mut is_word_start) = (0, true);
    while let Some(&byte) = text.get(index) {
        let next = at(text, index + 1);
        let is_home = byte == b'~' && is_word_start && matches!(next, 0 | b'/' | b' ' | b'\t' | b':');
        out.push(if is_home { b'/' } else { byte });
        index += if is_home && next == b'/' { 2 } else { 1 };
        is_word_start = matches!(byte, b' ' | b'\t');
    }
    Cow::Owned(out)
}
