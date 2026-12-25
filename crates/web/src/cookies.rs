use crate::text::{Text, count, is_blank, starts_with, trim_end, until};

const COOKIES: usize = 64;
const NAME: usize = 63;
const VALUE: usize = 511;
const DOMAIN: usize = 95;
const PATH: usize = 95;
const KEY: usize = 23;
const LINE: usize = 767;
const HEADER: &[u8] = b"set-cookie:";

#[derive(Clone, Copy)]
struct Cookie {
    domain: Text<DOMAIN>,
    path: Text<PATH>,
    name: Text<NAME>,
    value: Text<VALUE>,
    secure: bool,
    this_host_only: bool,
    hidden_from_scripts: bool,
    expires_ms: Option<u64>,
}

pub struct Jar {
    cookies: [Option<Cookie>; COOKIES],
}

pub struct Request<'a> {
    pub host: &'a [u8],
    pub path: &'a [u8],
    pub secure: bool,
    pub from_script: bool,
    pub now_ms: u64,
}

fn domain_matches(host: &[u8], domain: &[u8]) -> bool {
    let Some(before) = host.len().checked_sub(domain.len()).filter(|_| !domain.is_empty()) else { return false };
    host[before..].eq_ignore_ascii_case(domain) && (before == 0 || host[before - 1] == b'.')
}

fn path_matches(path: &[u8], cookie_path: &[u8]) -> bool {
    match path.strip_prefix(cookie_path) {
        Some([]) => true,
        Some(rest) => cookie_path.is_empty() || cookie_path.ends_with(b"/") || rest.starts_with(b"/"),
        None => false,
    }
}

fn has_two_labels(domain: &[u8]) -> bool {
    domain.len() > 2 && domain[1..domain.len() - 1].contains(&b'.')
}

fn take<'a>(text: &mut &'a [u8], max: usize, stops: &[u8]) -> &'a [u8] {
    let len = until(text, |byte| byte == 0 || stops.contains(&byte)).len().min(max);
    let (taken, rest) = text.split_at(len);
    *text = rest;
    trim_end(taken)
}

fn skip_blanks(text: &mut &[u8]) {
    *text = &text[count(text, is_blank)..];
}

fn seconds(text: &[u8]) -> i64 {
    let (sign, digits) = text.strip_prefix(b"-").map_or((1, text), |digits| (-1, digits));
    let digits = digits.iter().take_while(|byte| byte.is_ascii_digit());
    let value = |value: i64, digit: &u8| value.wrapping_mul(10).wrapping_add(i64::from(digit - b'0'));
    digits.fold(0, value).wrapping_mul(sign)
}

fn folder(path: &[u8]) -> &[u8] {
    let last = path.iter().rposition(|&byte| byte == b'/').unwrap_or(0);
    if path.is_empty() { b"/" } else { &path[..=last] }
}

impl Default for Jar {
    fn default() -> Self {
        Self::new()
    }
}

impl Jar {
    pub const fn new() -> Self {
        Self { cookies: [None; COOKIES] }
    }

    pub fn clear(&mut self) {
        self.cookies.fill(None);
    }

    pub fn set(&mut self, host: &[u8], request_path: &[u8], mut text: &[u8], now_ms: u64) -> bool {
        skip_blanks(&mut text);
        let name = Text::cut(take(&mut text, NAME, b"=;"));
        let Some(rest) = text.strip_prefix(b"=").filter(|_| !name.is_empty()) else { return false };
        text = rest;
        let mut cookie = Cookie {
            domain: Text::EMPTY,
            path: Text::EMPTY,
            name,
            value: Text::cut(take(&mut text, VALUE, b";\r\n")),
            secure: false,
            this_host_only: true,
            hidden_from_scripts: false,
            expires_ms: None,
        };
        let mut max_age = None;
        while let Some(rest) = text.strip_prefix(b";") {
            text = rest;
            skip_blanks(&mut text);
            let key = take(&mut text, KEY, b"=;\r\n");
            let mut value: &[u8] = &[];
            if let Some(rest) = text.strip_prefix(b"=") {
                text = rest;
                skip_blanks(&mut text);
                value = take(&mut text, VALUE, b";\r\n");
            }
            let is = |name: &[u8]| key.eq_ignore_ascii_case(name);
            if is(b"secure") {
                cookie.secure = true;
            } else if is(b"httponly") {
                cookie.hidden_from_scripts = true;
            } else if is(b"path") {
                cookie.path = Text::cut(value);
            } else if is(b"domain") {
                let domain = value.strip_prefix(b".").unwrap_or(value);
                if !domain.is_empty() {
                    cookie.domain = Text::cut(domain);
                    cookie.this_host_only = false;
                }
            } else if is(b"max-age") {
                max_age = Some(seconds(value));
            }
            skip_blanks(&mut text);
        }
        self.keep(cookie, host, request_path, max_age, now_ms)
    }

    fn keep(&mut self, mut cookie: Cookie, host: &[u8], path: &[u8], max_age: Option<i64>, now_ms: u64) -> bool {
        if let Some(..=0) = max_age {
            let domain = if cookie.domain.is_empty() { host } else { &cookie.domain };
            for slot in &mut self.cookies {
                slot.take_if(|old| {
                    old.name.eq_ignore_ascii_case(&cookie.name) && old.domain.eq_ignore_ascii_case(domain)
                });
            }
            return true;
        }
        cookie.expires_ms = max_age.map(|age| now_ms.wrapping_add(age.cast_unsigned().wrapping_mul(1000)));
        if cookie.this_host_only {
            cookie.domain = Text::cut(host);
        } else if !domain_matches(host, &cookie.domain) || !has_two_labels(&cookie.domain) {
            return false;
        }
        if cookie.path.is_empty() {
            cookie.path = Text::cut(folder(path));
        }
        let slot = self.slot(&cookie);
        self.cookies[slot] = Some(cookie);
        true
    }

    fn slot(&self, cookie: &Cookie) -> usize {
        let same = |old: &Cookie| {
            old.name.eq_ignore_ascii_case(&cookie.name)
                && old.domain.eq_ignore_ascii_case(&cookie.domain)
                && old.path.eq_ignore_ascii_case(&cookie.path)
        };
        let position = |wanted: &dyn Fn(&Option<Cookie>) -> bool| self.cookies.iter().position(wanted);
        let soonest = || {
            let expires = |slot: &usize| self.cookies[*slot].and_then(|old| old.expires_ms).unwrap_or(u64::MAX);
            (0..COOKIES).min_by_key(expires).unwrap_or(0)
        };
        position(&|old| old.as_ref().is_some_and(same)).or_else(|| position(&Option::is_none)).unwrap_or_else(soonest)
    }

    pub fn header(&mut self, request: &Request, out: &mut [u8]) -> usize {
        let mut len = 0;
        for slot in &mut self.cookies {
            slot.take_if(|cookie| cookie.expires_ms.is_some_and(|expires| expires <= request.now_ms));
            let Some(cookie) = slot else { continue };
            let host_matches = if cookie.this_host_only {
                request.host.eq_ignore_ascii_case(&cookie.domain)
            } else {
                domain_matches(request.host, &cookie.domain)
            };
            let allowed = (request.secure || !cookie.secure) && !(request.from_script && cookie.hidden_from_scripts);
            if !allowed || !host_matches || !path_matches(request.path, &cookie.path) {
                continue;
            }
            let separator: &[u8] = if len > 0 { b"; " } else { b"" };
            let parts = [separator, &cookie.name, b"=", &cookie.value];
            let Some(room) = out.get_mut(len..len + parts.iter().map(|part| part.len()).sum::<usize>()) else { break };
            let mut at = 0;
            for part in parts {
                room[at..at + part.len()].copy_from_slice(part);
                at += part.len();
            }
            len += at;
        }
        len
    }

    pub fn keep_all(&mut self, host: &[u8], path: &[u8], response: &[u8], now_ms: u64) -> usize {
        let mut kept = 0;
        for at in 0..response.len().saturating_sub(HEADER.len()) {
            if at > 0 && response[at - 1] != b'\n' || !starts_with(&response[at..], HEADER) {
                continue;
            }
            let rest = &response[at + HEADER.len()..];
            let line = &rest[..until(rest, |byte| b"\r\n".contains(&byte)).len().min(LINE)];
            kept += usize::from(self.set(host, path, line, now_ms));
            if rest[line.len()..].len() > 3 && rest[line.len()..].starts_with(b"\r\n\r") {
                break;
            }
        }
        kept
    }
}
