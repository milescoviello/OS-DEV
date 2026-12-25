use alloc::vec::Vec;

use crate::bindings::*;
use crate::calls::{ask, call};
use crate::files::with_name;

pub struct Socket(u64);

impl Socket {
    pub fn connect([a, b, c, d]: [u8; 4], port: u16) -> Option<Self> {
        const INTERNET: u64 = 2;
        const STREAM: u64 = 1;
        let socket = Self(u64::try_from(ask(SYS_socket, [INTERNET, STREAM])).ok()?);
        let [low, high] = port.to_le_bytes();
        let address = [a, b, c, d, low, high];
        // SAFETY: the kernel only reads the address.
        let result = unsafe { call(SYS_connect, [socket.0, address.as_ptr().addr() as u64, 0, 0, 0, 0]) };
        (result >= 0).then_some(socket)
    }

    pub fn read(&self, out: &mut [u8]) -> Option<usize> {
        // SAFETY: the kernel writes at most `out.len()` bytes there.
        let len = unsafe { call(SYS_fdread, [self.0, out.as_mut_ptr().addr() as u64, out.len() as u64, 0, 0, 0]) };
        usize::try_from(len).ok()
    }

    pub fn write(&self, data: &[u8]) -> bool {
        // SAFETY: the kernel only reads the data.
        unsafe { call(SYS_fdwrite, [self.0, data.as_ptr().addr() as u64, data.len() as u64, 0, 0, 0]) >= 0 }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        ask(SYS_fdclose, [self.0]);
    }
}

fn parse_address(text: &[u8]) -> Option<[u8; 4]> {
    let mut parts = text.split(|&byte| byte == b'.').map(|part| core::str::from_utf8(part).ok()?.parse().ok());
    let address = [parts.next()??, parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(address)
}

pub fn resolve(host: &[u8]) -> Option<[u8; 4]> {
    parse_address(host).or_else(|| {
        let mut room = [0_u8; 80];
        let resolve = |name| {
            // SAFETY: the kernel reads the name and writes at most `room.len()` bytes.
            unsafe { call(SYS_resolve, [name, room.as_mut_ptr().addr() as u64, room.len() as u64, 0, 0, 0]) }
        };
        with_name(host, resolve).filter(|&result| result >= 0)?;
        parse_address(room.split(|byte| !byte.is_ascii_digit() && *byte != b'.').next()?)
    })
}

pub fn fetch(host: &[u8], path: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut page: Vec<u8> = Vec::new();
    page.try_reserve_exact(most).ok()?;
    let start = page.as_mut_ptr().addr() as u64;
    // SAFETY: the kernel reads the names and writes at most `most` bytes.
    let fetch = |host, path| unsafe { call(SYS_http, [host, path, start, most as u64, 0, 0]) };
    let len = usize::try_from(with_name(host, |host| with_name(path, |path| fetch(host, path)))??).ok()?;
    // SAFETY: the kernel wrote that many bytes.
    unsafe { page.set_len(len.min(most)) };
    Some(page)
}

pub fn open_web_socket(url: &[u8]) -> Option<i32> {
    let mut status = 0_i32;
    let status = (&raw mut status).addr() as u64;
    // SAFETY: the kernel reads the address of the site and writes the status.
    let socket = with_name(url, |url| unsafe { call(SYS_ws_open, [url, status, 0, 0, 0, 0]) })?;
    i32::try_from(socket).ok().filter(|&socket| socket >= 0)
}

pub fn exchange<'a>(socket: i32, sent: &[u8], received: &'a mut [u8]) -> Option<(&'a [u8], usize)> {
    let mut count = 0_i32;
    let (from, to) = (sent.as_ptr().addr() as u64, received.as_mut_ptr().addr() as u64);
    let sizes = [sent.len() as u64, received.len() as u64];
    let id = i64::from(socket).cast_unsigned();
    // SAFETY: the kernel reads what is sent, writes at most `received.len()` bytes, and writes the count.
    let len = unsafe { call(SYS_ws_exchange, [id, from, sizes[0], to, sizes[1], (&raw mut count).addr() as u64]) };
    Some((received.get(..usize::try_from(len).ok()?)?, usize::try_from(count).ok()?))
}

pub fn accept(port: u16, request: &mut [u8]) -> Option<&[u8]> {
    let start = request.as_mut_ptr().addr() as u64;
    // SAFETY: the kernel writes at most `request.len()` bytes there.
    let len = unsafe { call(SYS_tcp_accept, [port.into(), start, request.len() as u64, 0, 0, 0]) };
    request.get(..usize::try_from(len).ok()?)
}

pub fn respond(response: &[u8]) {
    // SAFETY: the kernel only reads the response.
    unsafe { call(SYS_tcp_respond, [response.as_ptr().addr() as u64, response.len() as u64, 0, 0, 0, 0]) };
}
