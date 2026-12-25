use crate::text::{Text, count, is_blank, until};

const TAG: usize = 15;
const NAME: usize = 31;

#[derive(Clone, Copy, Default)]
pub struct Selector {
    pub tag: Text<TAG>,
    pub classes: Text<NAME>,
    pub id: Text<NAME>,
    pub attribute: Text<NAME>,
    pub value: Text<NAME>,
    pub operator: Option<u8>,
    pub inside_tag: Text<TAG>,
    pub inside_classes: Text<NAME>,
}

fn is_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
}

fn is_combinator(byte: u8) -> bool {
    is_blank(byte) || b">+~".contains(&byte)
}

fn take<'a>(text: &mut &'a [u8], wanted: impl Fn(u8) -> bool) -> &'a [u8] {
    let (taken, rest) = text.split_at(count(text, wanted));
    *text = rest;
    taken
}

fn skip_pseudo(text: &mut &[u8]) {
    *text = text.strip_prefix(b":").unwrap_or(text);
    take(text, |byte| byte.is_ascii_alphanumeric() || byte == b'-');
    let mut depth = 0;
    let len = text.iter().position(|&byte| {
        depth += i32::from(byte == b'(') - i32::from(byte == b')');
        depth == 0
    });
    if text.starts_with(b"(") {
        *text = &text[len.map_or(text.len(), |len| len + 1)..];
    }
}

impl Selector {
    fn attribute_test(&mut self, text: &mut &[u8]) {
        let name = until(text, |byte| b"]=~^$*".contains(&byte));
        let name = &name[..name.len().min(NAME)];
        self.attribute = Text::cut(name).lowercase();
        *text = &text[name.len()..];
        let operator = text.first().copied().filter(|operator| b"~^$*".contains(operator));
        if operator.is_some() {
            *text = &text[1..];
        }
        if let Some(value) = text.strip_prefix(b"=") {
            self.operator = operator.or(Some(b'='));
            let quote = value.first().copied().filter(|byte| b"\"'".contains(byte));
            let value = &value[usize::from(quote.is_some())..];
            let value = until(value, |byte| byte == b']' || Some(byte) == quote);
            self.value = Text::cut(value);
        }
        take(text, |byte| byte != b']');
        *text = text.strip_prefix(b"]").unwrap_or(text);
    }

    fn simple(mut text: &[u8]) -> Option<Self> {
        let mut selector = Self::default();
        let tag = &text[..count(text, |byte| byte.is_ascii_alphanumeric()).min(TAG)];
        selector.tag = Text::cut(tag).lowercase();
        text = &text[tag.len()..];
        while let Some(&kind) = text.first() {
            text = &text[1..];
            match kind {
                b'.' => {
                    if !selector.classes.is_empty() {
                        selector.classes.add(b" ");
                    }
                    selector.classes.add(take(&mut text, is_name));
                }
                b'#' => selector.id = Text::cut(take(&mut text, is_name)),
                b'[' => selector.attribute_test(&mut text),
                b':' => {
                    let is_root = text
                        .strip_prefix(b"root")
                        .is_some_and(|rest| rest.first().is_none_or(|byte| !byte.is_ascii_alphanumeric()));
                    if is_root && selector.tag.is_empty() {
                        selector.tag = Text::cut(b"html");
                    }
                    skip_pseudo(&mut text);
                }
                _ => return None,
            }
        }
        let parts: [&[u8]; 4] = [&selector.tag, &selector.classes, &selector.id, &selector.attribute];
        parts.iter().any(|part| !part.is_empty()).then_some(selector)
    }

    pub fn parse(text: &[u8]) -> Option<Self> {
        let Some(last) = last_combinator(text) else { return Self::simple(text) };
        let own = &text[last..];
        let mut selector = Self::simple(&own[count(own, is_combinator)..])?;
        let before = &text[..text[..last].iter().rposition(|&byte| !is_combinator(byte)).map_or(0, |at| at + 1)];
        let inside = Self::simple(&before[start_of_last(before)..])?;
        if inside.tag.is_empty() && inside.classes.is_empty() {
            return None;
        }
        selector.inside_tag = inside.tag;
        selector.inside_classes = inside.classes;
        Some(selector)
    }
}

fn last_combinator(text: &[u8]) -> Option<usize> {
    let (mut last, mut depth) = (None, 0_usize);
    for (at, &byte) in text.iter().enumerate() {
        match byte {
            b'[' => depth += 1,
            b']' => depth = depth.saturating_sub(1),
            _ if depth == 0 && is_combinator(byte) => last = Some(at),
            _ => {}
        }
    }
    last
}

fn start_of_last(text: &[u8]) -> usize {
    let mut depth = 0_usize;
    let combinator = text.iter().rposition(|&byte| {
        match byte {
            b']' => depth += 1,
            b'[' => depth = depth.saturating_sub(1),
            _ => return depth == 0 && is_combinator(byte),
        }
        false
    });
    combinator.map_or(0, |at| at + 1)
}

pub fn has_class(value: &[u8], class: &[u8]) -> bool {
    !class.is_empty() && value.split(|&byte| is_blank(byte)).any(|word| word == class)
}

fn listed(classes: &[u8]) -> impl Iterator<Item = &[u8]> {
    classes.split(|&byte| byte == b' ').filter(|class| !class.is_empty())
}

pub fn has_classes(value: &[u8], classes: &[u8]) -> bool {
    listed(classes).all(|class| has_class(value, class))
}

pub fn class_count(classes: &[u8]) -> usize {
    listed(classes).count()
}
