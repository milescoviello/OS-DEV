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

pub fn follow(base: &[u8], reference: &[u8]) -> Vec<u8> {
    if is_absolute(reference) {
        return reference[..reference.len().min(MAX_URL)].to_vec();
    }
    if reference.is_empty() {
        return base.split(|&byte| byte == b'#').next().unwrap_or(base).to_vec();
    }
    crate::network::resolve(base, reference)
}

pub fn script(reference: &[u8]) -> Option<&[u8]> {
    starts(reference, b"javascript:").then(|| &reference[b"javascript:".len()..])
}
