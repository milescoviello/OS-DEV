use core::ffi::c_int;

use capi::export;
use capi::memory::{bytes, zeroed};
use net::tcp::Read;

use super::stream::Stream;
use crate::lock::Lock;
use crate::log;

const REQUEST_MS: u64 = 2000;
const MS_PER_TICK: u64 = 10;

/// Programs serve one client at a time and name no connection, so there is one for all of them.
static SERVED: Lock<Option<Stream>> = Lock::new(None);

pub fn announce(port: u16) {
    static KNOWN: Lock<[u16; 8]> = Lock::new([0; 8]);
    let mut known = KNOWN.lock();
    if known.contains(&port) {
        return;
    }
    if let Some(free) = known.iter_mut().find(|known| **known == 0) {
        *free = port;
    }
    drop(known);
    log!("[net] tcp listening on port {port} (server app is up)");
}

fn serve(next: Option<Stream>) {
    let before = core::mem::replace(&mut *SERVED.lock(), next);
    if let Some(stream) = before {
        stream.close();
    }
}

fn served() -> Option<Stream> {
    *SERVED.lock()
}

pub fn accept(port: u16, most_ms: u64) -> Option<Stream> {
    announce(port);
    Stream::accept(port, most_ms)
}

pub fn accept_request(port: u16, request: &mut [u8], most_ms: u64) -> Option<(Stream, usize)> {
    let stream = accept(port, most_ms)?;
    match stream.read(request, REQUEST_MS) {
        Read::Data(len) => Some((stream, len)),
        _ => {
            stream.close();
            None
        }
    }
}

fn status(done: Option<()>) -> c_int {
    if done.is_some() { 0 } else { -1 }
}

export! {
    unsafe fn net_tcp_accept(port: u16, request: *mut u8, max: c_int, ticks: u64) -> c_int {
        let request = zeroed(request, max.max(0) as usize);
        let accepted = accept_request(port, request, ticks * MS_PER_TICK);
        accepted.map_or(-1, |(stream, len)| { serve(Some(stream)); len as c_int })
    }
    unsafe fn net_tcp_respond(response: *const u8, len: c_int) -> c_int {
        let sent = served().map(|stream| stream.write(bytes(response.cast(), len)));
        serve(None);
        status(sent.map(|_| ()))
    }
    unsafe fn net_tcp_serve(
        port: u16, response: *const u8, len: c_int, request: *mut u8, max: c_int, ticks: u64,
    ) -> c_int {
        let request = zeroed(request, max.max(0) as usize);
        let accepted = accept_request(port, request, ticks * MS_PER_TICK);
        accepted.map_or(-1, |(stream, received)| {
            let _ = stream.write(bytes(response.cast(), len));
            stream.close();
            received as c_int
        })
    }
}
