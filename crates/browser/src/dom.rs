use alloc::vec::Vec;
use core::ops::Range;

use js::Element;
use web::attributes;
use web::css::Selector;
use web::text::Text;

use crate::html::{is_space, tag_len};
use crate::sheet;

pub const MAX_FOUND: usize = 256;
const MAX_NAME: usize = 15;

fn name_len(html: &[u8]) -> usize {
    html.iter().take(MAX_NAME).take_while(|byte| byte.is_ascii_alphanumeric()).count()
}

fn starts_element(html: &[u8], at: usize) -> bool {
    html[at] == b'<' && name_len(&html[at + 1..]) > 0
}

fn starts_with_id(html: &[u8], id: &[u8]) -> bool {
    let Some([quote @ (b'"' | b'\''), rest @ ..]) = html.strip_prefix(b"id=") else { return false };
    rest.strip_prefix(id).is_some_and(|rest| rest.first() == Some(quote))
}

pub fn locate(html: &[u8], element: Element) -> Option<usize> {
    match element {
        Element::At(at) => usize::try_from(at).ok().filter(|&at| at < html.len() && starts_element(html, at)),
        Element::Named(b"") => None,
        Element::Named(id) => (0..html.len()).filter(|&at| starts_with_id(&html[at..], id)).find_map(|at| {
            let start = html[..at].iter().rposition(|&byte| byte == b'<')?;
            starts_element(html, start).then_some(start)
        }),
    }
}

pub fn attributes_at(html: &[u8], start: usize) -> Option<Range<usize>> {
    let from = start + 1 + name_len(html.get(start + 1..)?);
    let len = html[from..].iter().position(|&byte| byte == b'>')?;
    Some(from..from + len)
}

pub fn inner(html: &[u8], start: usize) -> Option<Range<usize>> {
    let name = &html[start + 1..][..name_len(&html[start + 1..])];
    let from = attributes_at(html, start)?.end + 1;
    let mut depth = 1;
    for at in (from..html.len()).filter(|&at| html[at] == b'<') {
        let rest = &html[at + 1..];
        if rest.strip_prefix(b"/").is_some_and(|rest| rest.starts_with(name)) {
            depth -= 1;
            if depth == 0 {
                return Some(from..at);
            }
        } else if let Some(rest) = rest.strip_prefix(name)
            && matches!(rest.first(), Some(b' ' | b'>' | b'/'))
        {
            depth += 1;
        }
    }
    None
}

pub fn outer(html: &[u8], start: usize) -> Option<Range<usize>> {
    let end = inner(html, start)?.end;
    Some(start..end + html[end..].iter().position(|&byte| byte == b'>')? + 1)
}

fn tag_name(html: &[u8], start: usize) -> Text<MAX_NAME> {
    let name = &html[start + 1..];
    let len = name.iter().take_while(|&&byte| !is_space(byte) && !matches!(byte, b'>' | b'/')).count();
    Text::cut(&name[..len]).lowercase()
}

pub fn select(html: &[u8], selector: &Selector, most: usize) -> Vec<usize> {
    let mut found = Vec::new();
    let mut at = 0;
    while found.len() < most
        && let Some(start) = html[at..].iter().position(|&byte| byte == b'<').map(|offset| at + offset)
    {
        at = start + 1;
        let name = tag_name(html, start);
        if name.is_empty() || b"!?".contains(&name[0]) {
            continue;
        }
        let from = start + 1 + name.len();
        let end = from + tag_len(&html[from..]);
        at = end;
        if matches!(&*name, b"script" | b"style") {
            let is_end = |&at: &usize| {
                let rest = html[at..].strip_prefix(b"</");
                rest.is_some_and(|rest| crate::value::starts(rest, &name))
            };
            at = (end..html.len()).find(is_end).map_or(html.len(), |close| close + 1);
            continue;
        }
        if sheet::selects(selector, sheet::Element { tag: &name, attributes: &html[from..end] }) {
            found.push(start);
        }
    }
    found
}

fn end_of_element(html: &[u8], start: usize) -> usize {
    let end = inner(html, start).map_or(start, |inner| inner.end);
    html[end..].iter().position(|&byte| byte == b'>').map_or(html.len(), |offset| end + offset + 1)
}

fn elements_in(html: &[u8], range: Range<usize>) -> Vec<usize> {
    let mut found = Vec::new();
    let mut at = range.start;
    while at < range.end {
        if starts_element(html, at) {
            found.push(at);
            at = end_of_element(html, at);
        } else {
            at += 1;
        }
    }
    found
}

pub fn children(html: &[u8], start: usize) -> Vec<usize> {
    inner(html, start).map_or(Vec::new(), |inner| elements_in(html, inner))
}

fn contains(html: &[u8], start: usize, position: usize) -> bool {
    inner(html, start).is_some_and(|inner| inner.contains(&position))
}

pub fn parent(html: &[u8], start: usize) -> Option<usize> {
    (0..start).rev().find(|&at| starts_element(html, at) && contains(html, at, start))
}

pub fn sibling(html: &[u8], start: usize, forward: bool) -> Option<usize> {
    let range = match parent(html, start) {
        Some(parent) => inner(html, parent)?,
        None => 0..html.len(),
    };
    let siblings = elements_in(html, range);
    if forward { siblings.into_iter().find(|&at| at > start) } else { siblings.into_iter().rfind(|&at| at < start) }
}

pub fn closest(html: &[u8], start: usize, selector: &Selector) -> Option<usize> {
    let found = select(html, selector, MAX_FOUND);
    found.into_iter().rfind(|&at| at == start || at < start && contains(html, at, start))
}

pub fn attribute_value(html: &[u8], attributes: Range<usize>, name: &[u8]) -> Option<Range<usize>> {
    let value = attributes::find(&html[attributes], name)?;
    let start = value.as_ptr().addr() - html.as_ptr().addr();
    Some(start..start + value.len())
}

pub fn attribute_with_name(html: &[u8], attributes: Range<usize>, name: &[u8]) -> Option<Range<usize>> {
    let is_blank = |at: usize| matches!(html[at], b' ' | b'\t');
    let start = attributes.clone().find(|&at| {
        let after = at + name.len();
        (at == attributes.start || is_blank(at - 1))
            && crate::value::starts(&html[at..attributes.end], name)
            && (after >= attributes.end || is_blank(after) || html[after] == b'=')
    })?;
    let from = (attributes.start..start).rev().take_while(|&at| is_blank(at)).last().unwrap_or(start);
    let mut end = start + name.len();
    let skip_blanks = |mut at: usize| {
        while at < attributes.end && is_blank(at) {
            at += 1;
        }
        at
    };
    end = skip_blanks(end);
    if end < attributes.end && html[end] == b'=' {
        end = skip_blanks(end + 1);
        let rest = &html[end..attributes.end];
        end += match rest.first() {
            Some(quote @ (b'"' | b'\'')) => {
                rest[1..].iter().position(|byte| byte == quote).map_or(rest.len(), |len| len + 2)
            }
            _ => rest.iter().take_while(|byte| !matches!(byte, b' ' | b'\t')).count(),
        };
    }
    Some(from..end)
}
