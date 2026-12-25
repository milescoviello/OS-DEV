use net::tcp::Read;

use super::stream::Stream;
use crate::lock::Lock;
use crate::log;

const REQUEST_MS: u64 = 2000;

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

pub fn serve(next: Option<Stream>) {
    let before = core::mem::replace(&mut *SERVED.lock(), next);
    if let Some(stream) = before {
        stream.close();
    }
}

pub fn served() -> Option<Stream> {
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
