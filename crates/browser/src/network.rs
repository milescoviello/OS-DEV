use alloc::vec::Vec;

use web::{http, url};

use crate::browser::Certificate;
use crate::platform::{HttpRequest, Post};
use crate::value::starts;

const MAX_URL: usize = 2048;
const MAX_HOST: usize = 253;
const MAX_REDIRECTS: usize = 5;
const MAX_PICTURES: usize = 6;
const MAX_PICTURE: usize = 1 << 20;

pub struct Loaded {
    pub response: Option<Vec<u8>>,
    pub pictures: Vec<(Vec<u8>, Vec<u8>)>,
    pub certificate: Option<Certificate>,
    pub failure: Vec<u8>,
    pub has_unknown_root: bool,
}

type Send<'a> = &'a mut dyn FnMut(&HttpRequest) -> Option<Vec<u8>>;

pub fn resolve(base: &[u8], reference: &[u8]) -> Vec<u8> {
    let mut resolved = alloc::vec![0; MAX_URL];
    match url::resolve(base, reference, &mut resolved) {
        Some(len) => resolved.truncate(len),
        None => resolved = reference.to_vec(),
    }
    resolved
}

fn request<'a>(url: &'a [u8], post: Option<Post<'a>>, is_stream: bool) -> HttpRequest<'a> {
    let (host, path) = url::split(url, MAX_HOST);
    let path = path.unwrap_or(b"/");
    HttpRequest { host, path, is_secure: url.starts_with(b"https://"), post, is_stream }
}

pub fn status(response: &[u8]) -> i32 {
    let code = response.split(|&byte| byte == b' ').skip(1).find(|word| !word.is_empty()).unwrap_or(b"");
    let digits = code.iter().take(3).take_while(|byte| byte.is_ascii_digit());
    digits.fold(0, |status, digit| status * 10 + i32::from(digit - b'0'))
}

pub fn split_response(mut response: Vec<u8>) -> (Vec<u8>, usize) {
    let start = response.windows(4).position(|four| four == b"\r\n\r\n").map_or(0, |at| at + 4);
    if http::is_chunked(&response[..start]) {
        let limit = response.len();
        let len = http::dechunk(&mut response[start..], limit);
        response.truncate(start + len);
    }
    (response, start)
}

pub fn get(send: Send, url: &[u8], post: Option<Post>, is_stream: bool) -> Option<(i32, Vec<u8>)> {
    let mut url = url.to_vec();
    let mut post = post;
    for redirects in 0..=MAX_REDIRECTS {
        let response = send(&request(&url, post, is_stream)).filter(|response| !response.is_empty())?;
        let status = status(&response);
        let target = http::location(&response, MAX_URL).filter(|_| (300..400).contains(&status));
        if let Some(target) = target.filter(|_| redirects < MAX_REDIRECTS) {
            url = resolve(&url, target);
            post = None;
            continue;
        }
        let (mut response, start) = split_response(response);
        return Some((if status == 0 { 200 } else { status }, response.split_off(start)));
    }
    None
}

pub fn first_event(stream: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    let lines = stream.split(|&byte| byte == b'\n').map(|line| line.strip_suffix(b"\r").unwrap_or(line));
    for line in lines.take_while(|line| !line.is_empty()) {
        if let Some(value) = line.strip_prefix(b"data:") {
            if !data.is_empty() {
                data.push(b'\n');
            }
            data.extend_from_slice(value.strip_prefix(b" ").unwrap_or(value));
        }
    }
    data
}

fn is_supported(source: &[u8]) -> bool {
    let name = source.split(|&byte| byte == b'?').next().unwrap_or(source);
    ![&b".ico"[..], b".avif"].into_iter().any(|extension| crate::markdown::has_extension(name, extension))
}

fn pictures(send: Send, base: &[u8], html: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut found: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for at in (0..html.len()).filter(|&at| html[at] == b'<' && starts(&html[at + 1..], b"img")) {
        if found.len() >= MAX_PICTURES {
            break;
        }
        let attributes = &html[at + b"<img".len()..];
        let source = crate::picture::source(&attributes[..crate::html::tag_len(attributes)]);
        let Some(source) = source.filter(|source| is_supported(source)) else { continue };
        let is_inline = source.starts_with(b"data:") || source.starts_with(b"file:");
        if is_inline || found.iter().any(|(known, _)| known == source) {
            continue;
        }
        if let Some((_, data)) = get(&mut *send, &resolve(base, source), None, false)
            && !data.is_empty()
            && data.len() <= MAX_PICTURE
        {
            found.push((source.to_vec(), data));
        }
    }
    found
}

pub fn load(send: Send, url: &[u8]) -> Loaded {
    let response = send(&request(url, None, false)).filter(|response| !response.is_empty());
    let pictures = response.as_ref().map_or(Vec::new(), |response| pictures(send, url, response));
    Loaded { response, pictures, certificate: None, failure: Vec::new(), has_unknown_root: false }
}
