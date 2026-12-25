use super::{at, from};

#[derive(Clone, Copy)]
pub struct Pattern<'a> {
    text: &'a [u8],
    ignores_case: bool,
}

fn class_len(text: &[u8]) -> usize {
    let mut len = 1 + usize::from(at(text, 1) == b'^');
    len += usize::from(at(text, len) == b']');
    from(text, len).iter().position(|&byte| byte == b']').map_or(text.len(), |more| len + more + 1)
}

pub fn is_word_byte(byte: u8) -> bool {
    super::is_name_byte(byte)
}

impl<'a> Pattern<'a> {
    pub fn new(text: &'a [u8], ignores_case: bool) -> Self {
        Self { text, ignores_case }
    }

    fn fold(self, byte: u8) -> u8 {
        if self.ignores_case { byte.to_ascii_lowercase() } else { byte }
    }

    fn is_in_class(self, class: &[u8], byte: u8) -> bool {
        let is_negated = at(class, 1) == b'^';
        let mut index = 1 + usize::from(is_negated);
        let mut is_in = false;
        while !matches!(at(class, index), 0 | b']') {
            let first = self.fold(class[index]);
            let last = if at(class, index + 1) == b'-' { at(class, index + 2) } else { 0 };
            if last != 0 && last != b']' {
                is_in |= (first..=self.fold(last)).contains(&self.fold(byte));
                index += 2;
            } else {
                is_in |= first == self.fold(byte);
            }
            index += 1;
        }
        is_in != is_negated
    }

    fn repeat(self, rest: &[u8], line: &[u8], start: usize, fits: impl Fn(u8) -> bool) -> Option<usize> {
        let len = from(line, start).iter().take_while(|&&byte| fits(byte)).count();
        (start..=start + len).rev().find_map(|end| self.end_of_match(rest, line, end))
    }

    fn end_of_match(self, mut text: &[u8], line: &[u8], mut index: usize) -> Option<usize> {
        loop {
            let next = line.get(index).copied();
            let is_same = |wanted: u8| move |byte: u8| self.fold(byte) == self.fold(wanted);
            let is_repeatable = |wanted: u8| move |byte: u8| wanted == b'.' || is_same(wanted)(byte);
            let len = match text {
                [] => return Some(index),
                [b'[', ..] => {
                    let len = class_len(text);
                    let class = &text[..len];
                    if at(text, len) == b'*' {
                        return self.repeat(&text[len + 1..], line, index, |byte| self.is_in_class(class, byte));
                    }
                    next.filter(|&byte| self.is_in_class(class, byte))?;
                    len
                }
                [b'\\', wanted, b'*', rest @ ..] => return self.repeat(rest, line, index, is_repeatable(*wanted)),
                [b'\\', wanted, ..] => {
                    next.filter(|&byte| is_same(*wanted)(byte))?;
                    2
                }
                [wanted, b'*', rest @ ..] => return self.repeat(rest, line, index, is_repeatable(*wanted)),
                [b'$'] => return next.is_none().then_some(index),
                [wanted, ..] => {
                    next.filter(|&byte| is_repeatable(*wanted)(byte))?;
                    1
                }
            };
            text = &text[len..];
            index += 1;
        }
    }

    pub fn find(self, line: &[u8], first: usize) -> Option<(usize, usize)> {
        if let Some(rest) = self.text.strip_prefix(b"^") {
            return self.end_of_match(rest, line, first).map(|end| (first, end));
        }
        (first..=line.len()).find_map(|start| Some((start, self.end_of_match(self.text, line, start)?)))
    }

    pub fn is_in(self, line: &[u8]) -> bool {
        self.find(line, 0).is_some()
    }

    pub fn is_word_in(self, line: &[u8]) -> bool {
        let is_word = |index: usize| is_word_byte(at(line, index));
        if let Some(rest) = self.text.strip_prefix(b"^") {
            return self.end_of_match(rest, line, 0).is_some_and(|end| !is_word(end));
        }
        (0..=line.len())
            .filter(|&start| start == 0 || !is_word(start - 1))
            .any(|start| self.end_of_match(self.text, line, start).is_some_and(|end| !is_word(end)))
    }

    pub fn is_whole(self, line: &[u8]) -> bool {
        let text = self.text.strip_prefix(b"^").unwrap_or(self.text);
        self.end_of_match(text, line, 0) == Some(line.len())
    }
}

pub fn matches_name(pattern: &[u8], name: &[u8]) -> bool {
    let (mut at_pattern, mut at_name) = (0, 0);
    let mut last_star = None;
    while at_name < name.len() {
        let wanted = at(pattern, at_pattern);
        if wanted == b'*' {
            last_star = Some((at_pattern, at_name));
            at_pattern += 1;
        } else if wanted == b'?' || wanted.eq_ignore_ascii_case(&name[at_name]) {
            (at_pattern, at_name) = (at_pattern + 1, at_name + 1);
        } else if let Some((star, start)) = last_star {
            last_star = Some((star, start + 1));
            (at_pattern, at_name) = (star + 1, start + 1);
        } else {
            return false;
        }
    }
    from(pattern, at_pattern).iter().all(|&byte| byte == b'*')
}
