use core::ops::Range;

use super::fixed::is_space;

const MAX_STEPS: usize = 65536;

pub struct Tag<'a> {
    pub name: &'a [u8],
    pub closes: bool,
    pub body: &'a [u8],
    pub start: usize,
    pub end: usize,
}

impl<'a> Tag<'a> {
    pub fn is(&self, name: &[u8]) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    pub fn is_empty(&self) -> bool {
        self.body.ends_with(b"/")
    }

    pub fn attribute(&self, name: &[u8], max: usize) -> Option<&'a [u8]> {
        attribute(self.body, name, max)
    }
}

pub struct Tags<'a> {
    text: &'a [u8],
    at: usize,
    steps: usize,
}

impl<'a> Tags<'a> {
    pub fn new(text: &'a [u8], start: usize) -> Self {
        Self { text, at: start, steps: 0 }
    }

    fn after(&self, start: usize, end: &[u8]) -> usize {
        let found = self.text[start..].windows(end.len()).position(|window| window == end);
        found.map_or(self.text.len(), |at| start + at + end.len())
    }
}

impl<'a> Iterator for Tags<'a> {
    type Item = Tag<'a>;

    fn next(&mut self) -> Option<Tag<'a>> {
        while self.steps < MAX_STEPS {
            self.steps += 1;
            let start = self.at;
            self.at += 1;
            if *self.text.get(start)? != b'<' {
                continue;
            }
            let tag = &self.text[start + 1..];
            if matches!(tag.first()?, b'!' | b'?') {
                self.at = if tag.starts_with(b"!--") && tag.len() > 3 {
                    self.after(start + 4, b"-->")
                } else {
                    self.after(start + 1, b">")
                };
                continue;
            }
            let closes = tag[0] == b'/';
            let body = &tag[usize::from(closes)..];
            let name =
                &body[..body.iter().position(|&byte| is_space(byte) || b">/".contains(&byte)).unwrap_or(body.len())];
            self.at = self.after(start + 1 + usize::from(closes) + name.len(), b">");
            let body = &body
                [..body[name.len()..].iter().position(|&byte| byte == b'>').map_or(body.len(), |at| name.len() + at)];
            return Some(Tag { name, closes, body, start, end: self.at });
        }
        None
    }
}

fn until_zero(text: &[u8]) -> &[u8] {
    &text[..text.iter().position(|&byte| byte == 0).unwrap_or(text.len())]
}

fn trim_start(text: &[u8]) -> &[u8] {
    &text[text.iter().take_while(|&&byte| is_space(byte)).count()..]
}

fn values<'a>(text: &'a [u8], name: &[u8], before: &[u8], mark: &[u8]) -> Option<&'a [u8]> {
    text.windows(name.len()).enumerate().find_map(|(at, word)| {
        let starts = at == 0 || is_space(text[at - 1]) || before.contains(&text[at - 1]);
        if !starts || !word.eq_ignore_ascii_case(name) {
            return None;
        }
        trim_start(&text[at + name.len()..]).strip_prefix(mark).map(trim_start)
    })
}

pub fn attribute<'a>(body: &'a [u8], name: &[u8], max: usize) -> Option<&'a [u8]> {
    let value = values(body, name, b";\"'", b"=")?;
    let (value, len) = match value.split_first() {
        Some((quote @ (b'"' | b'\''), quoted)) => (quoted, quoted.iter().position(|byte| byte == quote)),
        _ => (value, value.iter().position(|&byte| is_space(byte) || b">/".contains(&byte))),
    };
    Some(until_zero(&value[..len.unwrap_or(value.len()).min(max)]))
}

pub fn style<'a>(style: &'a [u8], name: &[u8], max: usize) -> Option<&'a [u8]> {
    let value = values(style, name, b";", b":")?;
    let value = &value[..value.iter().position(|&byte| byte == b';').unwrap_or(value.len()).min(max)];
    Some(&value[..value.iter().rposition(|&byte| !is_space(byte)).map_or(0, |at| at + 1)])
}

pub fn find_definition(text: &[u8], id: &[u8]) -> Option<Range<usize>> {
    let definition =
        Tags::new(text, 0).find(|tag| !tag.closes && !tag.name.is_empty() && tag.attribute(b"id", 63) == Some(id))?;
    if definition.is_empty() {
        return Some(definition.start..definition.end);
    }
    let mut depth = 1;
    for tag in Tags::new(text, definition.end).filter(|tag| tag.is(definition.name)) {
        if tag.closes {
            depth -= 1;
        } else if !tag.is_empty() {
            depth += 1;
        }
        if depth == 0 {
            return Some(definition.start..tag.end);
        }
    }
    Some(definition.start..text.len())
}
