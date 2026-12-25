use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};

use capi::export;
use capi::memory::{bytes, zeroed};
use net::tcp::Read;
use tls::https::has_first_event;
use web::url;

use super::names;
use super::stream::Stream;
use crate::{cookies, timer};

const PORT: i32 = 80;
const MOST_MS: u64 = 6000;
const LONGEST_HOST: usize = 255;

enum Kind<'a> {
    Page,
    FirstEvent,
    Post { content_type: &'a [u8], body: &'a [u8] },
}

fn join(parts: &[&[u8]]) -> Option<Vec<u8>> {
    let mut all = Vec::new();
    all.try_reserve_exact(parts.iter().map(|part| part.len()).sum()).ok()?;
    parts.iter().for_each(|part| all.extend_from_slice(part));
    Some(all)
}

pub fn connect(authority: &[u8]) -> Option<Stream> {
    let (host, port) = url::host_port(authority, LONGEST_HOST, PORT);
    Stream::connect(names::find(host)?, port as u16).ok()
}

fn send(stream: Stream, authority: &[u8], path: &[u8], kind: &Kind) -> Option<()> {
    const END: &[u8] = b"\r\nConnection: close\r\nUser-Agent: OS-DEV/0.1\r\n\r\n";
    let (host, _) = url::host_port(authority, LONGEST_HOST, PORT);
    if let Kind::Post { content_type, body } = kind {
        let mut digits = [0; 20];
        let len = decimal(body.len(), &mut digits);
        let head = [b"POST ", path, b" HTTP/1.0\r\nHost: ", authority, b"\r\nContent-Type: ", content_type];
        stream.write(&join(&[&join(&head)?, b"\r\nContent-Length: ", len, END])?)?;
        return stream.write(body);
    }
    let mut cookie = [0; 1024];
    let cookie = match kind {
        Kind::Page => cookies::for_request(host, path, false, &mut cookie),
        _ => &[],
    };
    let name: &[u8] = if cookie.is_empty() { b"" } else { b"\r\nCookie: " };
    stream.write(&join(&[b"GET ", path, b" HTTP/1.0\r\nHost: ", authority, name, cookie, END])?)
}

fn decimal(mut value: usize, digits: &mut [u8; 20]) -> &[u8] {
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            return &digits[start..];
        }
    }
}

fn receive(stream: Stream, stops_at_event: bool, out: &mut [u8]) -> usize {
    let end = timer::ms() + MOST_MS;
    let mut len = 0;
    while len < out.len()
        && let Some(rest) = end.checked_sub(timer::ms())
        && let Read::Data(more) = stream.read(&mut out[len..], rest)
    {
        len += more;
        if stops_at_event && has_first_event(&out[..len]) {
            break;
        }
    }
    len
}

fn fetch(authority: &[u8], path: &[u8], kind: &Kind, out: &mut [u8]) -> Option<usize> {
    if out.is_empty() {
        return Some(0);
    }
    let path = url::request_path(path);
    let stream = connect(authority)?;
    let len = send(stream, authority, path, kind).map(|()| receive(stream, matches!(kind, Kind::FirstEvent), out));
    stream.close();
    if matches!(kind, Kind::Page) {
        cookies::keep(url::host_port(authority, LONGEST_HOST, PORT).0, path, &out[..len?]);
    }
    len
}

pub fn get(authority: &[u8], path: &[u8], out: &mut [u8]) -> Option<usize> {
    fetch(authority, path, &Kind::Page, out)
}

fn status(len: Option<usize>) -> c_int {
    len.map_or(-1, |len| len as c_int)
}

export! {
    unsafe fn http_get(host: *const c_char, path: *const c_char, out: *mut c_char, max: c_int) -> c_int {
        let (host, path) = (CStr::from_ptr(host).to_bytes(), CStr::from_ptr(path).to_bytes());
        status(get(host, path, zeroed(out.cast(), max.max(0) as usize)))
    }
    unsafe fn http_get_sse(host: *const c_char, path: *const c_char, out: *mut c_char, max: c_int) -> c_int {
        let (host, path) = (CStr::from_ptr(host).to_bytes(), CStr::from_ptr(path).to_bytes());
        status(fetch(host, path, &Kind::FirstEvent, zeroed(out.cast(), max.max(0) as usize)))
    }
    unsafe fn http_post(
        host: *const c_char, path: *const c_char, ctype: *const c_char, body: *const c_char, bodylen: c_int,
        out: *mut c_char, max: c_int,
    ) -> c_int {
        let (host, path) = (CStr::from_ptr(host).to_bytes(), CStr::from_ptr(path).to_bytes());
        let content_type = if ctype.is_null() { b"text/plain" } else { CStr::from_ptr(ctype).to_bytes() };
        let kind = Kind::Post { content_type, body: bytes(body, bodylen) };
        status(fetch(host, path, &kind, zeroed(out.cast(), max.max(0) as usize)))
    }
}
