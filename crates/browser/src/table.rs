use alloc::vec;
use alloc::vec::Vec;

use web::{attributes, entity};

use crate::parse::Parser;
use crate::platform::Platform;
use crate::style::Look;
use crate::value::starts;

const MAX_COLUMNS: usize = 16;
const MAX_CELL: usize = 63;
const FIELDS: [&[u8]; 4] = [b"<input", b"<button", b"<select", b"<textarea"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Row,
    RowEnd,
    Cell { is_header: bool },
    CellEnd,
    TableEnd,
}

fn part_at(html: &[u8], at: usize) -> Option<(Part, usize)> {
    let inner = html[at..].strip_prefix(b"<")?;
    let is_closing = inner.starts_with(b"/");
    let name = &inner[usize::from(is_closing)..];
    let name = &name[..name.iter().take_while(|byte| byte.is_ascii_alphabetic()).count()];
    let end = html[at..].iter().position(|&byte| byte == b'>').map_or(html.len(), |end| at + end + 1);
    let part = match (is_closing, name.len(), name) {
        (false, 2, name) if name.eq_ignore_ascii_case(b"tr") => Part::Row,
        (true, 2, name) if name.eq_ignore_ascii_case(b"tr") => Part::RowEnd,
        (false, 2, name) if name.eq_ignore_ascii_case(b"td") => Part::Cell { is_header: false },
        (false, 2, name) if name.eq_ignore_ascii_case(b"th") => Part::Cell { is_header: true },
        (true, 2, name) if name.eq_ignore_ascii_case(b"td") || name.eq_ignore_ascii_case(b"th") => Part::CellEnd,
        (true, 5, name) if name.eq_ignore_ascii_case(b"table") => Part::TableEnd,
        _ => return None,
    };
    Some((part, end))
}

fn skip_element<'a>(html: &'a [u8], name: &[u8]) -> &'a [u8] {
    let is_end = |&at: &usize| html[at..].starts_with(b"</") && starts(&html[at + 2..], name);
    let Some(close) = (0..html.len()).find(is_end) else { return b"" };
    let rest = &html[close..];
    &rest[(rest.iter().take_while(|&&byte| byte != b'>').count() + 1).min(rest.len())..]
}

fn cell_text(mut html: &[u8]) -> Vec<u8> {
    let mut text = Vec::new();
    let mut has_space = false;
    while let Some(&first) = html.first()
        && text.len() < MAX_CELL
    {
        if first == b'<' {
            let name = [&b"script"[..], b"style"].into_iter().find(|name| starts(&html[1..], name));
            html = &html[(tag_end(html) + 1).min(html.len())..];
            if let Some(name) = name {
                html = skip_element(html, name);
            }
            continue;
        }
        let (byte, len) = match first {
            b'&' => entity::decode(html).unwrap_or((first, 1)),
            0x80.. => {
                let (code_point, len) = entity::utf8(html);
                (entity::ascii(code_point), len.max(1))
            }
            _ => (first, 1),
        };
        html = &html[len..];
        if matches!(byte, b' ' | b'\t' | b'\n' | b'\r') {
            has_space = true;
            continue;
        }
        if has_space && !text.is_empty() {
            text.push(b' ');
        }
        has_space = false;
        if text.len() < MAX_CELL {
            text.push(byte);
        }
    }
    text
}

fn tag_end(html: &[u8]) -> usize {
    html.iter().position(|&byte| byte == b'>').unwrap_or(html.len())
}

pub fn has_field(html: &[u8]) -> bool {
    let mut depth = 1;
    for at in (0..html.len()).filter(|&at| html[at] == b'<') {
        let rest = &html[at..];
        if starts(rest, b"</table") {
            depth -= 1;
        } else if starts(rest, b"<table") {
            depth += 1;
        } else if FIELDS.iter().any(|field| starts(rest, field)) {
            return true;
        }
        if depth == 0 {
            break;
        }
    }
    false
}

enum Item<'a> {
    Row,
    Cell { text: Vec<u8>, span: usize, is_header: bool, column: usize },
    End(&'a [u8]),
}

fn walk<'a>(html: &'a [u8], mut each: impl FnMut(Item<'a>)) {
    let (mut at, mut column, mut depth) = (0, 0, 1);
    while let Some(tag) = html[at..].iter().position(|&byte| byte == b'<').map(|offset| at + offset) {
        if starts(&html[tag..], b"<table") {
            depth += 1;
            at = tag + b"<table".len();
            continue;
        }
        let Some((part, end)) = part_at(html, tag) else {
            at = (tag + tag_end(&html[tag..]) + 1).min(html.len());
            continue;
        };
        at = end;
        match part {
            Part::TableEnd => {
                depth -= 1;
                if depth == 0 {
                    return each(Item::End(&html[end..]));
                }
            }
            Part::Row => {
                each(Item::Row);
                column = 0;
            }
            Part::Cell { is_header } => {
                let len = (end..html.len()).find(|&at| part_at(html, at).is_some());
                let close = len.unwrap_or(html.len());
                let attributes = &html[(tag + 3).min(end)..end.max(tag + 4) - 1];
                let span = attributes::find(attributes, b"colspan").and_then(|value| crate::value::number(value));
                let span = span.map_or(1, |(span, _)| span.clamp(1, MAX_COLUMNS as i32) as usize);
                each(Item::Cell { text: cell_text(&html[end..close]), span, is_header, column });
                column += span;
                at = close;
            }
            Part::RowEnd | Part::CellEnd => {}
        }
    }
}

impl<P: Platform> Parser<'_, P> {
    pub fn table(&mut self, html: &[u8]) -> usize {
        let mut widths = vec![0; MAX_COLUMNS];
        let mut len = html.len();
        walk(html, |item| match item {
            Item::Cell { text, span: 1, column, .. } if column < MAX_COLUMNS => {
                widths[column] = text.len().max(widths[column]);
            }
            Item::End(rest) => len = html.len() - rest.len(),
            _ => {}
        });
        self.line_break(true);
        walk(html, |item| match item {
            Item::Row => self.line_break(false),
            Item::Cell { mut text, span, is_header, column } => {
                let columns = column.min(MAX_COLUMNS)..(column + span).min(MAX_COLUMNS);
                let width: usize = widths[columns].iter().sum();
                text.resize(width.clamp(text.len(), MAX_CELL + 1), b' ');
                self.literal(&text, if is_header { Look::Bold } else { Look::Normal }, None);
            }
            Item::End(_) => {}
        });
        self.line_break(true);
        len
    }
}
