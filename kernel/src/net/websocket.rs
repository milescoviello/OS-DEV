use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};

use capi::export;
use capi::memory::{bytes, zeroed as zeroed_at};
use crypto::sha1::sha1;
use net::tcp::Read;
use web::websocket::{Frame, base64, handshake_status, read_frame, write_frame, write_handshake};

use super::stream::Stream;
use super::{http, server, zeroed};
use crate::bindings::{tls_ws_close, tls_ws_open, tls_ws_read, tls_ws_write};
use crate::lock::Lock;
use crate::{random, timer};

const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;

const LONGEST_FRAME: usize = 128 * 1024;
const LONGEST_SERVED: usize = 8 * 1024;
const LONGEST_HEADER: usize = 16;
const LONGEST_AUTHORITY: usize = 255;
const RECORD_HEADER: usize = 5;
const READ_MS: u64 = 600;
const ANSWER_MS: u64 = 3000;
const EXCHANGE_MS: u64 = 4000;
const SERVE_MS: u64 = 60_000;
const SWITCHING: u16 = 101;
const HEADERS_END: &[u8] = b"\r\n\r\n";

enum Link {
    Plain(Stream),
    Secure,
}

struct Session {
    link: Link,
    unread: Vec<u8>,
}

static SESSION: Lock<Option<Session>> = Lock::new(None);

impl Link {
    fn open(is_secure: bool, authority: &[u8]) -> Option<Self> {
        if !is_secure {
            return http::connect(authority).map(Self::Plain);
        }
        let mut name = [0; LONGEST_AUTHORITY + 1];
        name.get_mut(..authority.len())?.copy_from_slice(authority);
        // SAFETY: the name ends in a zero byte, because the authority is shorter than its room.
        (unsafe { tls_ws_open(name.as_ptr().cast()) } == 0).then_some(Self::Secure)
    }

    fn read(&self, out: &mut [u8]) -> Option<usize> {
        match self {
            Self::Plain(stream) => match stream.read(out, READ_MS) {
                Read::Data(len) => Some(len),
                Read::Nothing => Some(0),
                Read::End => None,
            },
            // SAFETY: the pointer and the length are those of the slice.
            Self::Secure => usize::try_from(unsafe { tls_ws_read(out.as_mut_ptr(), out.len() as c_int) }).ok(),
        }
    }

    fn write(&self, data: &[u8]) -> Option<()> {
        match self {
            Self::Plain(stream) => stream.write(data),
            // SAFETY: as above.
            Self::Secure => (unsafe { tls_ws_write(data.as_ptr(), data.len() as c_int) } >= 0).then_some(()),
        }
    }

    fn close(&self) {
        match self {
            Self::Plain(stream) => stream.close(),
            // SAFETY: takes no arguments.
            Self::Secure => unsafe { tls_ws_close() },
        }
    }

    fn write_masked(&self, opcode: u8, data: &[u8]) -> Option<()> {
        let mut mask = [0; 4];
        random::fill(&mut mask);
        let mut frame = zeroed(data.len() + LONGEST_HEADER)?;
        let len = write_frame(opcode, data, Some(mask), &mut frame)?;
        self.write(&frame[..len])
    }
}

fn find(text: &[u8], wanted: &[u8]) -> Option<usize> {
    text.windows(wanted.len()).position(|part| part.eq_ignore_ascii_case(wanted))
}

fn shake_hands(link: &Link, authority: &[u8], path: &[u8], status: &mut u16) -> Option<Vec<u8>> {
    let (mut number, mut key, mut request, mut response) = ([0; 16], [0; 24], [0; 640], [0; 2047]);
    random::fill(&mut number);
    base64(&number, &mut key)?;
    let len = write_handshake(authority, path, &key, &mut request)?;
    link.write(&request[..len])?;
    let end = timer::ms() + ANSWER_MS;
    let mut len = 0;
    while len < response.len() && timer::ms() < end {
        let Some(more) = link.read(&mut response[len..]) else { break };
        len += more;
        if find(&response[..len], HEADERS_END).is_some() {
            break;
        }
    }
    let response = &response[..len];
    *status = handshake_status(response).unwrap_or(0);
    let start = find(response, HEADERS_END).filter(|_| *status == SWITCHING)? + HEADERS_END.len();
    super::copy(&response[start..])
}

fn open(url: &[u8], status: &mut u16) -> Option<()> {
    let before = SESSION.lock().take();
    if let Some(session) = before {
        session.link.close();
    }
    let (is_secure, rest) = match (url.strip_prefix(b"wss://"), url.strip_prefix(b"ws://")) {
        (Some(rest), _) => (true, rest),
        (_, Some(rest)) => (false, rest),
        _ => return None,
    };
    let end = rest.iter().position(|&byte| byte == b'/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let link = Link::open(is_secure, authority)?;
    let Some(unread) = shake_hands(&link, authority, if path.is_empty() { b"/" } else { path }, status) else {
        link.close();
        return None;
    };
    *SESSION.lock() = Some(Session { link, unread });
    Some(())
}

fn split_record(records: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&[opcode, a, b, c, d], rest) = records.split_first_chunk()?;
    let (data, rest) = rest.split_at_checked(u32::from_le_bytes([a, b, c, d]) as usize)?;
    Some((opcode, data, rest))
}

fn read_frames(
    input: &mut [u8],
    len: &mut usize,
    payload: &mut [u8],
    mut use_frame: impl FnMut(u8, &[u8]) -> bool,
) -> bool {
    loop {
        match read_frame(&input[..*len], payload) {
            Frame::Partial => return true,
            Frame::TooLong(_) => return false,
            Frame::Whole(header, used) => {
                input.copy_within(used..*len, 0);
                *len -= used;
                if header.opcode == CLOSE
                    || matches!(header.opcode, TEXT | BINARY)
                        && !use_frame(header.opcode, &payload[..header.len as usize])
                {
                    return false;
                }
            }
        }
    }
}

fn receive_records(session: &Session, out: &mut [u8], count: &mut c_int) -> Option<usize> {
    let (mut input, mut payload) = (zeroed(LONGEST_FRAME)?, zeroed(LONGEST_FRAME)?);
    let mut len = session.unread.len();
    input[..len].copy_from_slice(&session.unread);
    let mut written = 0;
    let end = timer::ms() + EXCHANGE_MS;
    while timer::ms() < end {
        let goes_on = read_frames(&mut input, &mut len, &mut payload, |opcode, data| {
            let Some(room) = out.get_mut(written..written + RECORD_HEADER + data.len()) else { return false };
            let [a, b, c, d] = (data.len() as u32).to_le_bytes();
            room[..RECORD_HEADER].copy_from_slice(&[opcode, a, b, c, d]);
            room[RECORD_HEADER..].copy_from_slice(data);
            written += room.len();
            *count += 1;
            true
        });
        if !goes_on || len == input.len() {
            break;
        }
        match session.link.read(&mut input[len..]) {
            None => break,
            Some(0) if *count > 0 => break,
            Some(more) => len += more,
        }
    }
    Some(written)
}

fn exchange(mut records: &[u8], out: &mut [u8], count: &mut c_int) -> Option<usize> {
    let session = SESSION.lock().take()?;
    while let Some((opcode, data, rest)) = split_record(records) {
        if data.len() <= LONGEST_FRAME {
            let _ = session.link.write_masked(if opcode == BINARY { BINARY } else { TEXT }, data);
        }
        records = rest;
    }
    let written = receive_records(&session, out, count);
    if matches!(session.link, Link::Plain(_)) {
        let _ = session.link.write_masked(CLOSE, b"");
    }
    session.link.close();
    written
}

fn accept_key(request: &[u8]) -> Option<[u8; 28]> {
    const NAME: &[u8] = b"sec-websocket-key:";
    const LONGEST_KEY: usize = 95;
    const SUFFIX: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let value = &request[find(request, NAME)? + NAME.len()..];
    let end = value.iter().position(|byte| matches!(byte, b'\r' | b'\n'))?;
    let key = value[..end].trim_ascii();
    let mut text = [0; LONGEST_KEY + SUFFIX.len()];
    let whole = text.get_mut(..key.len() + SUFFIX.len()).filter(|_| !key.is_empty())?;
    whole[..key.len()].copy_from_slice(key);
    whole[key.len()..].copy_from_slice(SUFFIX);
    let mut accept = [0; 28];
    base64(&sha1(whole), &mut accept)?;
    Some(accept)
}

fn answer(stream: Stream, opcode: u8, data: &[u8]) -> Option<()> {
    let mut frame = zeroed(data.len() + LONGEST_HEADER)?;
    let len = write_frame(opcode, data, None, &mut frame)?;
    stream.write(&frame[..len])
}

fn serve_client(stream: Stream, last: &mut [u8]) -> Option<c_int> {
    let (mut input, mut payload) = (zeroed(LONGEST_SERVED)?, zeroed(LONGEST_SERVED)?);
    let (mut len, mut count) = (0, 0);
    let end = timer::ms() + SERVE_MS;
    while let Some(rest) = end.checked_sub(timer::ms()).filter(|_| len < input.len())
        && let Read::Data(more) = stream.read(&mut input[len..], rest)
    {
        len += more;
        let goes_on = read_frames(&mut input, &mut len, &mut payload, |opcode, data| {
            let is_answered = answer(stream, opcode, data).is_some();
            count += 1;
            if let Some(room) = last.len().checked_sub(1) {
                let len = data.len().min(room);
                last[..len].copy_from_slice(&data[..len]);
                last[len] = 0;
            }
            is_answered
        });
        if !goes_on {
            break;
        }
    }
    let _ = answer(stream, CLOSE, b"");
    Some(count)
}

fn serve(port: u16, last: &mut [u8]) -> Option<c_int> {
    let mut request = [0; 2047];
    let (stream, len) = server::accept_request(port, &mut request, SERVE_MS)?;
    let count = match accept_key(&request[..len]) {
        Some(key) => {
            let start: &[u8] = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                                Sec-WebSocket-Accept: ";
            let response = [start, &key, HEADERS_END];
            response.iter().try_for_each(|part| stream.write(part)).and_then(|()| serve_client(stream, last))
        }
        None => {
            let _ = stream.write(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\nnot a WebSocket upgrade\n");
            None
        }
    };
    stream.close();
    count
}

export! {
    unsafe fn ws_open(url: *const c_char, status: *mut c_int) -> c_int {
        let mut found = 0;
        let is_open = open(CStr::from_ptr(url).to_bytes(), &mut found).is_some();
        status.write(found.into());
        if is_open { 1 } else { -1 }
    }
    unsafe fn ws_exchange(
        _id: c_int, sent: *const c_char, len: c_int, out: *mut c_char, max: c_int, count: *mut c_int,
    ) -> c_int {
        let mut received = 0;
        let written = exchange(bytes(sent, len), zeroed_at(out.cast(), max.max(0) as usize), &mut received);
        count.write(received);
        written.map_or(-1, |len| len as c_int)
    }
    unsafe fn ws_serve(port: u16, last: *mut c_char, max: c_int, count: *mut c_int) -> c_int {
        let served = serve(port, zeroed_at(last.cast(), max.max(0) as usize));
        if let Some(count) = count.as_mut() {
            *count = served.unwrap_or(0);
        }
        served.unwrap_or(-1)
    }
}
