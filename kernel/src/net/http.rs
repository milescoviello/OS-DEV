use alloc::vec::Vec;

use net::tcp::Read;
use web::url;

use super::names;
use super::stream::Stream;
use crate::{cookies, timer};

const PORT: i32 = 80;
const MOST_MS: u64 = 6000;
const LONGEST_HOST: usize = 255;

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

fn send(stream: Stream, authority: &[u8], path: &[u8]) -> Option<()> {
    const END: &[u8] = b"\r\nConnection: close\r\nUser-Agent: OS-DEV/0.1\r\n\r\n";
    let (host, _) = url::host_port(authority, LONGEST_HOST, PORT);
    let mut cookie = [0; 1024];
    let cookie = cookies::for_request(host, path, false, &mut cookie);
    let name: &[u8] = if cookie.is_empty() { b"" } else { b"\r\nCookie: " };
    stream.write(&join(&[b"GET ", path, b" HTTP/1.0\r\nHost: ", authority, name, cookie, END])?)
}

fn receive(stream: Stream, out: &mut [u8]) -> usize {
    let end = timer::ms() + MOST_MS;
    let mut len = 0;
    while len < out.len()
        && let Some(rest) = end.checked_sub(timer::ms())
        && let Read::Data(more) = stream.read(&mut out[len..], rest)
    {
        len += more;
    }
    len
}

pub fn get(authority: &[u8], path: &[u8], out: &mut [u8]) -> Option<usize> {
    if out.is_empty() {
        return Some(0);
    }
    let path = url::request_path(path);
    let stream = connect(authority)?;
    let len = send(stream, authority, path).map(|()| receive(stream, out));
    stream.close();
    cookies::keep(url::host_port(authority, LONGEST_HOST, PORT).0, path, &out[..len?]);
    len
}
