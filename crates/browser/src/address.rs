use alloc::vec::Vec;

use crate::form::url_encode;
use crate::value::starts;

const MAX_URL: usize = 2048;
const SEARCH: &[u8] = b"https://html.duckduckgo.com/html/?q=";

pub fn is_absolute(url: &[u8]) -> bool {
    [&b"http://"[..], b"https://", b"file:"].into_iter().any(|scheme| url.starts_with(scheme))
}

pub fn is_home(url: &[u8]) -> bool {
    matches!(url, b"" | b"home")
}

pub fn from_typed(text: &[u8]) -> Vec<u8> {
    let text = web::text::trim(text);
    if is_absolute(text) || is_home(text) {
        return text.to_vec();
    }
    if text.contains(&b' ') || !text.contains(&b'.') {
        let mut url = SEARCH.to_vec();
        url_encode(text, &mut url);
        return url;
    }
    [b"https://", text].concat()
}

fn before_query(path: &[u8]) -> &[u8] {
    path.split(|byte| matches!(byte, b'?' | b'#')).next().unwrap_or(path)
}

fn without_dots(path: &[u8]) -> Vec<u8> {
    let plain = before_query(path);
    let mut parts: Vec<&[u8]> = Vec::new();
    for part in plain.split(|&byte| byte == b'/') {
        match part {
            b"" | b"." => {}
            b".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let mut clean = Vec::new();
    for part in &parts {
        clean.push(b'/');
        clean.extend_from_slice(part);
    }
    if parts.is_empty() || plain.ends_with(b"/") {
        clean.push(b'/');
    }
    clean.extend_from_slice(&path[plain.len()..]);
    clean
}

pub fn follow(base: &[u8], reference: &[u8]) -> Vec<u8> {
    if is_absolute(reference) {
        return reference[..reference.len().min(MAX_URL)].to_vec();
    }
    let (scheme, rest): (&[u8], &[u8]) = match base.strip_prefix(b"https://") {
        Some(rest) => (b"https://", rest),
        None => (b"http://", base.strip_prefix(b"http://").unwrap_or(base)),
    };
    if let Some(rest) = reference.strip_prefix(b"//") {
        return [scheme, rest].concat();
    }
    let host = rest.split(|&byte| byte == b'/').next().unwrap_or(rest);
    let known = before_query(&rest[host.len()..]);
    let path = match reference.first() {
        Some(b'/') => reference.to_vec(),
        Some(b'?') if known.is_empty() => [b"/", reference].concat(),
        Some(b'?') => [known, reference].concat(),
        _ => {
            let folder = known.iter().rposition(|&byte| byte == b'/').map_or(&b"/"[..], |last| &known[..=last]);
            [folder, reference].concat()
        }
    };
    let mut url = [scheme, host, &without_dots(&path)].concat();
    url.truncate(MAX_URL);
    url
}

pub fn script(reference: &[u8]) -> Option<&[u8]> {
    starts(reference, b"javascript:").then(|| &reference[b"javascript:".len()..])
}
