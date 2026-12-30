use net::Address;
use net::tcp::Read;

use super::stream::Stream;
use crate::lock::Lock;
use crate::{log, timer};

const REQUEST_MS: u64 = 2000;
const MOST_SERVERS: usize = 8;

/// Programs serve one client at a time and name no connection, so there is one for all of them.
static SERVED: Lock<Option<Stream>> = Lock::new(None);
static ASKED: Lock<[(u16, u64); MOST_SERVERS]> = Lock::new([(0, 0); MOST_SERVERS]);

pub fn announce(port: u16) {
    static KNOWN: Lock<[u16; MOST_SERVERS]> = Lock::new([0; MOST_SERVERS]);
    let mut known = KNOWN.lock();
    if known.contains(&port) {
        return;
    }
    let Some(free) = known.iter_mut().find(|known| **known == 0) else { return };
    *free = port;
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

pub fn is_expected_back(port: u16) -> bool {
    const LONGEST_ANSWER_MS: u64 = 30_000;
    let now = timer::ms();
    ASKED.lock().iter().any(|&(known, at)| known == port && now < at + LONGEST_ANSWER_MS)
}

fn note_asked(port: u16) {
    let mut asked = ASKED.lock();
    let known = asked.iter().position(|&(known, _)| known == port);
    let oldest = || (0..MOST_SERVERS).min_by_key(|&place| asked[place].1);
    if let Some(place) = known.or_else(oldest) {
        asked[place] = (port, timer::ms());
    }
}

pub fn accept(port: u16, most_ms: u64) -> Option<Stream> {
    announce(port);
    note_asked(port);
    Stream::accept((Address::NONE, port), most_ms)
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
