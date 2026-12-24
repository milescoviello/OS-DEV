use core::ops::Range;

use crate::attributes;
use crate::text::{Text, starts_with};

const LEAST_TEXT: usize = 140;
const MOST_TEXT: usize = 1 << 20;
const TAG: usize = 15;
const ARTICLE_IDS: [&[u8]; 2] = [b"mw-content-text", b"bodyContent"];
const LIKELY_IDS: [&[u8]; 6] = [b"content", b"main-content", b"main", b"primary", b"post", b"entry-content"];
const RAW_TEXT: [&[u8]; 2] = [b"script", b"style"];

fn is_tag(page: &[u8], at: usize, name: &[u8]) -> bool {
    let rest = page.get(at..).unwrap_or_default();
    starts_with(rest, name) && rest.get(name.len()).is_none_or(|byte| b"> \t\n\r/".contains(byte))
}

fn after_tag(page: &[u8], start: usize) -> usize {
    let mut quote = None;
    for (at, &byte) in page.iter().enumerate().skip(start + 1) {
        match (quote, byte) {
            (Some(open), _) if open == byte => quote = None,
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return at + 1,
            _ => {}
        }
    }
    page.len()
}

fn after_raw_text(page: &[u8], start: usize, name: &[u8]) -> usize {
    let closes = |at: &usize| page[*at..].starts_with(b"</") && starts_with(&page[at + 2..], name);
    (start..page.len()).find(closes).map_or(page.len(), |at| after_tag(page, at))
}

fn after_comment(page: &[u8], start: usize) -> Option<usize> {
    page[start..].strip_prefix(b"<!--")?;
    let end = page[start + 4..].windows(3).position(|three| three == b"-->");
    Some(end.map_or(page.len(), |at| start + 4 + at + 3))
}

fn after_skipped(page: &[u8], at: usize) -> Option<usize> {
    after_comment(page, at).or_else(|| {
        let name = RAW_TEXT.iter().find(|name| is_tag(page, at + 1, name))?;
        Some(after_raw_text(page, after_tag(page, at), name))
    })
}

fn closing_tag(page: &[u8], start: usize, name: &[u8]) -> Option<usize> {
    let (mut at, mut depth) = (start, 1);
    while at < page.len() {
        if page[at] != b'<' {
            at += 1;
            continue;
        }
        if let Some(after) = after_skipped(page, at) {
            at = after;
            continue;
        }
        if page.get(at + 1) == Some(&b'/') {
            depth -= i32::from(is_tag(page, at + 2, name));
            if depth == 0 {
                return Some(at);
            }
        } else {
            depth += i32::from(is_tag(page, at + 1, name));
        }
        at = after_tag(page, at);
    }
    None
}

fn text_len(html: &[u8]) -> usize {
    let (mut len, mut in_tag) = (0, false);
    for &byte in html {
        match byte {
            b'<' => in_tag = true,
            b'>' => in_tag = false,
            b' ' | b'\t' | b'\n' | b'\r' => {}
            _ => len += usize::from(!in_tag),
        }
        if len == MOST_TEXT {
            break;
        }
    }
    len
}

#[derive(Clone, Copy)]
struct Start {
    tag: Text<TAG>,
    at: usize,
}

#[derive(Default)]
struct Candidates {
    article_id: Option<Start>,
    articles: usize,
    article: Option<Start>,
    main: Option<Start>,
    main_role: Option<Start>,
    likely_id: Option<(usize, Start)>,
}

impl Candidates {
    fn find(page: &[u8]) -> Self {
        let mut found = Self::default();
        let mut at = 0;
        while at < page.len() {
            if page[at] != b'<' {
                at += 1;
                continue;
            }
            let rest = &page[at + 1..];
            let name = &rest[..rest.iter().take(TAG).take_while(|byte| byte.is_ascii_alphanumeric()).count()];
            at = if let Some(after) = after_skipped(page, at) {
                after
            } else {
                let end = after_tag(page, at);
                if !name.is_empty() {
                    let from = at + 1 + name.len();
                    let attributes = page.get(from..end.saturating_sub(1)).unwrap_or_default();
                    found.add(
                        Start { tag: Text::cut(name).lowercase(), at: end },
                        attributes,
                        is_tag(page, at + 1, b"article"),
                    );
                }
                end
            };
        }
        found
    }

    fn add(&mut self, start: Start, attributes: &[u8], is_article: bool) {
        let place = |of: &[&[u8]]| {
            let id = attributes::find(attributes, b"id")?;
            of.iter().position(|known| id.eq_ignore_ascii_case(known))
        };
        if *start.tag == *b"main" {
            self.main.get_or_insert(start);
        }
        if attributes::find(attributes, b"role").is_some_and(|role| role.eq_ignore_ascii_case(b"main")) {
            self.main_role.get_or_insert(start);
        }
        if place(&ARTICLE_IDS).is_some() {
            self.article_id.get_or_insert(start);
        }
        if let Some(rank) = place(&LIKELY_IDS).filter(|&rank| self.likely_id.is_none_or(|(best, _)| rank < best)) {
            self.likely_id = Some((rank, start));
        }
        if is_article {
            self.articles += 1;
            self.article.get_or_insert(start);
        }
    }
}

pub fn main_region(page: &[u8]) -> Option<Range<usize>> {
    let found = Candidates::find(page);
    let only_article = found.article.filter(|_| found.articles == 1);
    let likely = found.likely_id.map(|(_, start)| start);
    let starts = [found.article_id, only_article, found.main, found.main_role, likely];
    starts.into_iter().flatten().find_map(|start| {
        let end = closing_tag(page, start.at, &start.tag)?;
        (end > start.at && text_len(&page[start.at..end]) >= LEAST_TEXT).then_some(start.at..end)
    })
}
