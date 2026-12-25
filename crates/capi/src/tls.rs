use core::cell::UnsafeCell;
use core::ffi::{CStr, c_char, c_int};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU8, Ordering::Relaxed, Ordering::*};

use tls::certificate::{DateTime, HostMatch};
use tls::https::{Body, Request};
use tls::{Error, Peer, Session, Transport, connect};
use web::url;

use crate::bindings::{
    dns_resolve, kprintf, parse_ipv4, random_bytes, rtc_now, rtc_time, tcp_close, tcp_conn, tcp_connect, tcp_read,
    tcp_write,
};
use crate::export;
use crate::memory::{bytes, text, zeroed};

const HTTPS_PORT: i32 = 443;
const READ_TICKS: u64 = 300;
const MAX_FRAME: usize = 2000;
const FIRST_YEAR_OF_A_SET_CLOCK: i32 = 2020;

struct Tcp(tcp_conn);

impl Tcp {
    fn open(host: &[u8], port: i32) -> Result<Self, &'static CStr> {
        let mut name = [0u8; 256];
        name[..host.len()].copy_from_slice(host);
        let (name, mut address) = (name.as_ptr().cast(), [0; 4]);
        // SAFETY: `name` ends in a zero byte, because a host has at most 255, and `address` has the four bytes.
        if unsafe { parse_ipv4(name, address.as_mut_ptr()) != 0 && dns_resolve(name, address.as_mut_ptr()) != 0 } {
            return Err(c"DNS lookup failed");
        }
        // SAFETY: the connection holds only numbers, and `tcp_connect` fills them in.
        let mut connection = unsafe { core::mem::zeroed() };
        // SAFETY: both pointers are to live values of the right size.
        if unsafe { tcp_connect(&raw mut connection, address.as_ptr(), port as u16) } != 0 {
            return Err(c"TCP connect refused or timed out");
        }
        Ok(Self(connection))
    }
}

impl Drop for Tcp {
    fn drop(&mut self) {
        // SAFETY: `open` connected it, and nothing uses it after this.
        unsafe { tcp_close(&raw mut self.0) }
    }
}

impl Transport for Tcp {
    fn read(&mut self, out: &mut [u8]) -> Option<usize> {
        // SAFETY: `out` has room for the length given.
        usize::try_from(unsafe { tcp_read(&raw mut self.0, out.as_mut_ptr(), out.len() as c_int, READ_TICKS) }).ok()
    }

    fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        // SAFETY: `data` has the length given.
        let sent = unsafe { tcp_write(&raw mut self.0, data.as_ptr(), data.len() as c_int) };
        if sent < 0 { Err(Error::Failed) } else { Ok(()) }
    }

    fn log(&mut self, line: fmt::Arguments) {
        let mut text = Line { bytes: [0; 256], len: 0 };
        let _ = text.write_fmt(line);
        // SAFETY: the format takes one C string, and `text` always ends in a zero byte.
        unsafe { kprintf(c"[tls] %s\n".as_ptr(), text.bytes.as_ptr()) }
    }
}

struct Line {
    bytes: [u8; 256],
    len: usize,
}

impl Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let len = text.len().min(self.bytes.len() - 1 - self.len);
        self.bytes[self.len..self.len + len].copy_from_slice(&text.as_bytes()[..len]);
        self.len += len;
        Ok(())
    }
}

struct LastPeer {
    failure: AtomicPtr<c_char>,
    signature: AtomicI32,
    host: AtomicI32,
    anchored: AtomicBool,
    common_name: [AtomicU8; 64],
    not_after: [AtomicU8; 24],
}

static LAST: LastPeer = LastPeer {
    failure: AtomicPtr::new(c"unknown".as_ptr().cast_mut()),
    signature: AtomicI32::new(-2),
    host: AtomicI32::new(-2),
    anchored: AtomicBool::new(false),
    common_name: [const { AtomicU8::new(0) }; 64],
    not_after: [const { AtomicU8::new(0) }; 24],
};

fn store_text(to: &[AtomicU8], text: &[u8]) {
    to.iter().zip(text.iter().chain(core::iter::repeat(&0))).for_each(|(to, &byte)| to.store(byte, Relaxed));
}

impl LastPeer {
    fn set(&self, peer: &Peer, failure: &'static CStr) {
        self.failure.store(failure.as_ptr().cast_mut(), Relaxed);
        self.signature.store(peer.signature.map_or(-2, |valid| if valid.is_ok() { 0 } else { -1 }), Relaxed);
        let host = peer.host.map_or(-2, |host| match host {
            HostMatch::Yes => 1,
            HostMatch::No => 0,
            HostMatch::Unknown => -1,
        });
        self.host.store(host, Relaxed);
        self.anchored.store(peer.anchored, Relaxed);
        store_text(&self.common_name, peer.common_name.bytes());
        store_text(&self.not_after, peer.not_after.bytes());
    }
}

fn entropy() -> Option<[u8; 96]> {
    let mut bytes = [0; 96];
    // SAFETY: the pointer and length describe `bytes`.
    let result = unsafe { random_bytes(bytes.as_mut_ptr().cast(), bytes.len()) };
    (result == 0).then_some(bytes)
}

fn now() -> Option<DateTime> {
    let mut time = rtc_time { year: 0, month: 0, day: 0, hour: 0, min: 0, sec: 0 };
    // SAFETY: the pointer is to a live value of the right type.
    unsafe { rtc_now(&raw mut time) };
    (time.year >= FIRST_YEAR_OF_A_SET_CLOCK).then_some(DateTime {
        year: time.year as u16,
        month: time.month as u8,
        day: time.day as u8,
        hour: time.hour as u8,
        minute: time.min as u8,
        second: time.sec as u8,
    })
}

fn open(host: &[u8], port: i32) -> Option<Session<Tcp>> {
    let mut peer = Peer::default();
    LAST.set(&peer, c"unknown");
    let session = Tcp::open(host, port).and_then(|tcp| {
        let entropy = entropy().ok_or(c"no random numbers for the TLS keys")?;
        connect(tcp, host, &entropy, now(), &mut peer).map_err(|error| match error {
            Error::HelloNotSent => c"could not send the TLS ClientHello",
            Error::NoServerHello => c"no TLS ServerHello (server rejected our handshake)",
            Error::BadServerHello => c"malformed TLS ServerHello",
            Error::Refused => c"the certificate is not valid for this site",
            Error::OutOfMemory => c"out of memory",
            Error::Failed => c"unknown",
        })
    });
    LAST.set(&peer, session.as_ref().err().copied().unwrap_or(c"unknown"));
    session.ok()
}

fn close(mut session: Session<Tcp>) {
    if session.transport().0.up != 0 {
        session.close();
    }
}

fn fetch(authority: &[u8], path: &[u8], body: Option<Body>, first_event: bool, out: &mut [u8]) -> c_int {
    let (host, port) = url::host_port(authority, 255, HTTPS_PORT);
    let path = url::request_path(path);
    let Some(mut session) = open(host, port) else { return -1 };
    let mut cookie = [0; 1024];
    let cookie = cookies::for_request(host, path, &mut cookie);
    let received = Request { host: authority, path, cookie, body }.send(&mut session, first_event, out);
    close(session);
    let Ok(len) = received else { return -1 };
    cookies::keep(host, path, &out[..len]);
    len as c_int
}

#[cfg(feature = "cookies")]
mod cookies {
    use core::ffi::c_int;

    use crate::bindings::{cookie_harvest_from, cookie_header_for};

    fn c_string<const SIZE: usize>(text: &[u8]) -> [u8; SIZE] {
        let mut out = [0; SIZE];
        let len = text.len().min(SIZE - 1);
        out[..len].copy_from_slice(&text[..len]);
        out
    }

    pub fn for_request<'a>(host: &[u8], path: &[u8], out: &'a mut [u8; 1024]) -> &'a [u8] {
        let (host, path) = (c_string::<256>(host), c_string::<1024>(path));
        let (host, path, room) = (host.as_ptr().cast(), path.as_ptr().cast(), out.len() as c_int);
        // SAFETY: both strings end in a zero byte, and `out` has the room given.
        let len = unsafe { cookie_header_for(host, path, 1, out.as_mut_ptr().cast(), room) };
        &out[..usize::try_from(len).unwrap_or(0).min(out.len())]
    }

    pub fn keep(host: &[u8], path: &[u8], response: &[u8]) {
        let (host, path) = (c_string::<256>(host), c_string::<1024>(path));
        let (host, path, len) = (host.as_ptr().cast(), path.as_ptr().cast(), response.len() as c_int);
        // SAFETY: both strings end in a zero byte, and `response` has the length given.
        unsafe { cookie_harvest_from(host, path, response.as_ptr().cast(), len) };
    }
}

#[cfg(not(feature = "cookies"))]
mod cookies {
    pub fn for_request<'a>(_: &[u8], _: &[u8], _: &'a mut [u8; 1024]) -> &'a [u8] {
        &[]
    }

    pub fn keep(_: &[u8], _: &[u8], _: &[u8]) {}
}

/// The one WebSocket session. A second caller is turned away while one call runs.
struct WebSocket {
    busy: AtomicBool,
    session: UnsafeCell<Option<Session<Tcp>>>,
}

// SAFETY: `with` gives out the session only to the caller that set `busy`.
unsafe impl Sync for WebSocket {}

static WEB_SOCKET: WebSocket = WebSocket { busy: AtomicBool::new(false), session: UnsafeCell::new(None) };

impl WebSocket {
    fn with(&self, run: impl FnOnce(&mut Option<Session<Tcp>>) -> Option<c_int>) -> c_int {
        if self.busy.swap(true, Acquire) {
            return -1;
        }
        // SAFETY: `busy` was clear, so nobody else holds the session until it is cleared below.
        let result = run(unsafe { &mut *self.session.get() });
        self.busy.store(false, Release);
        result.unwrap_or(-1)
    }
}

export! {
    unsafe fn tls_get(host: *const c_char, path: *const c_char, out: *mut u8, max: c_int) -> c_int {
        fetch(text(host), text(path), None, false, zeroed(out, max.max(0) as usize))
    }
    unsafe fn tls_get_sse(host: *const c_char, path: *const c_char, out: *mut u8, max: c_int) -> c_int {
        fetch(text(host), text(path), None, true, zeroed(out, max.max(0) as usize))
    }
    unsafe fn tls_post(
        host: *const c_char, path: *const c_char, ctype: *const c_char, body: *const c_char, bodylen: c_int,
        out: *mut u8, max: c_int,
    ) -> c_int {
        let content_type = if ctype.is_null() { b"text/plain" } else { text(ctype) };
        let body = Body { content_type, bytes: bytes(body, bodylen) };
        fetch(text(host), text(path), Some(body), false, zeroed(out, max.max(0) as usize))
    }

    unsafe fn tls_ws_open(host: *const c_char) -> c_int {
        let (host, port) = url::host_port(text(host), 255, HTTPS_PORT);
        WEB_SOCKET.with(|session| {
            *session = None;
            *session = open(host, port);
            session.as_ref().map(|_| 0)
        })
    }
    unsafe fn tls_ws_write(data: *const u8, len: c_int) -> c_int {
        let data = bytes(data.cast(), len);
        WEB_SOCKET.with(|session| {
            let session = session.as_mut()?;
            data.chunks(MAX_FRAME).try_for_each(|part| session.write(part)).ok().map(|()| len)
        })
    }
    unsafe fn tls_ws_read(out: *mut u8, max: c_int) -> c_int {
        let out = zeroed(out, max.max(0) as usize);
        WEB_SOCKET.with(|session| {
            let data = session.as_mut()?.read(out.len())?;
            out[..data.len()].copy_from_slice(data);
            Some(data.len() as c_int)
        })
    }
}

export! {
    fn tls_ws_close() {
        WEB_SOCKET.with(|session| session.take().map(|session| { close(session); 0 }));
    }
    fn tls_fail_reason() -> *const c_char { LAST.failure.load(Relaxed) }
    fn tls_cert_status() -> c_int { LAST.signature.load(Relaxed) }
    fn tls_chain_anchored() -> c_int { LAST.anchored.load(Relaxed).into() }
    fn tls_host_match() -> c_int { LAST.host.load(Relaxed) }
    fn tls_leaf_cn() -> *const c_char { LAST.common_name.as_ptr().cast() }
    fn tls_leaf_expiry() -> *const c_char { LAST.not_after.as_ptr().cast() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ffi::c_void;
    use core::sync::atomic::AtomicU8;

    static NEXT: AtomicU8 = AtomicU8::new(0);

    #[unsafe(no_mangle)]
    unsafe extern "C" fn random_bytes(out: *mut c_void, len: usize) -> c_int {
        let value = NEXT.fetch_add(1, Relaxed);
        // SAFETY: the caller's buffer has `len` bytes.
        unsafe { out.cast::<u8>().write_bytes(value, len) };
        if value < 2 { 0 } else { -1 }
    }

    #[test]
    fn keys_come_from_the_system_and_a_connection_without_them_fails() {
        assert_eq!([entropy(), entropy(), entropy()], [Some([0; 96]), Some([1; 96]), None]);
    }
}
