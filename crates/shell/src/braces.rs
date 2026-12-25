use alloc::borrow::Cow;
use alloc::vec::Vec;
use core::ops::Range;

use super::format::push_number;
use super::from;

const LONGEST: usize = 64 << 10;

struct Sequence {
    first: i64,
    last: i64,
    step: i64,
    is_letters: bool,
    digits: usize,
}

fn number(text: &[u8]) -> Option<(i64, usize)> {
    let is_negative = text.starts_with(b"-");
    let sign = usize::from(is_negative);
    let len = text[sign..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    let digits = text[sign..sign + len].iter();
    let value = digits.fold(0_i64, |value, byte| value.wrapping_mul(10).wrapping_add((byte - b'0').into()));
    (len > 0).then_some((if is_negative { value.wrapping_neg() } else { value }, sign + len))
}

impl Sequence {
    fn parse(text: &[u8]) -> Option<Self> {
        if let &[first, b'.', b'.', last] = text
            && first.is_ascii_alphabetic()
            && last.is_ascii_alphabetic()
        {
            return Some(Self { first: first.into(), last: last.into(), step: 1, is_letters: true, digits: 0 });
        }
        let (first, first_len) = number(text)?;
        let rest = text[first_len..].strip_prefix(b"..")?;
        let (last, last_len) = number(rest)?;
        let step = match &rest[last_len..] {
            [] => 1,
            rest => {
                let rest = rest.strip_prefix(b"..")?;
                number(rest).filter(|&(_, len)| len == rest.len())?.0
            }
        };
        let is_padded = |text: &[u8], len| len > 1 && text[0] == b'0';
        let has_width = first >= 0 && last >= 0 && (is_padded(text, first_len) || is_padded(rest, last_len));
        let digits = if has_width { first_len.max(last_len) } else { 0 };
        Some(Self { first, last, step: step.wrapping_abs().max(1), is_letters: false, digits })
    }

    fn values(&self) -> impl Iterator<Item = i64> {
        let is_rising = self.first <= self.last;
        let next =
            move |value: &i64| if is_rising { value.checked_add(self.step) } else { value.checked_sub(self.step) };
        core::iter::successors(Some(self.first), next)
            .take_while(move |value| if is_rising { *value <= self.last } else { *value >= self.last })
    }
}

fn is_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

fn commas(text: &[u8]) -> impl Iterator<Item = usize> {
    let mut depth = 0;
    text.iter().enumerate().filter_map(move |(index, byte)| {
        match byte {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b',' if depth == 0 => return Some(index),
            _ => {}
        }
        None
    })
}

fn group_at(text: &[u8], start: usize) -> Option<Range<usize>> {
    if start > 0 && text[start - 1] == b'$' {
        return None;
    }
    let mut depth = 0;
    for (index, &byte) in text.iter().enumerate().skip(start) {
        match byte {
            _ if is_space(byte) => return None,
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            let content = &text[start + 1..index];
            let is_group =
                !content.is_empty() && (commas(content).next().is_some() || Sequence::parse(content).is_some());
            return is_group.then_some(start + 1..index);
        }
    }
    None
}

fn expand_group(text: &[u8], group: &Range<usize>) -> Option<Vec<u8>> {
    let word_start = text[..group.start - 1].iter().rposition(|&byte| is_space(byte)).map_or(0, |space| space + 1);
    let word_end = from(text, group.end + 1).iter().position(|&byte| is_space(byte));
    let word_end = word_end.map_or(text.len(), |len| group.end + 1 + len);
    let (before, after) = (&text[word_start..group.start - 1], &text[group.end + 1..word_end]);
    let content = &text[group.clone()];
    let mut out = text[..word_start].to_vec();
    let mut is_first = true;
    let mut add = |item: &[u8]| {
        if !core::mem::take(&mut is_first) {
            out.push(b' ');
        }
        [before, item, after].into_iter().for_each(|part| out.extend_from_slice(part));
        (out.len() < LONGEST).then_some(())
    };
    if commas(content).next().is_some() {
        let mut start = 0;
        for end in commas(content).chain([content.len()]) {
            add(&content[start..end])?;
            start = end + 1;
        }
    } else {
        let sequence = Sequence::parse(content)?;
        for value in sequence.values() {
            let mut item = Vec::new();
            if sequence.is_letters {
                item.push(value as u8);
            } else {
                push_number(&mut item, value);
                let zeros = sequence.digits.saturating_sub(item.len());
                item.splice(..0, core::iter::repeat_n(b'0', zeros));
            }
            add(&item)?;
        }
    }
    out.extend_from_slice(&text[word_end..]);
    Some(out)
}

pub fn expand(text: &[u8]) -> Cow<'_, [u8]> {
    const MOST_GROUPS: usize = 2001;
    let mut text = Cow::Borrowed(text);
    for _ in 0..MOST_GROUPS {
        let mut starts = text.iter().enumerate().filter(|(_, byte)| **byte == b'{').map(|(index, _)| index);
        let Some(group) = starts.find_map(|start| group_at(&text, start)) else { break };
        let Some(longer) = expand_group(&text, &group) else { break };
        text = Cow::Owned(longer);
    }
    text
}
