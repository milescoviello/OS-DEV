use core::ffi::c_int;

use net::Address;
use net::tcp::Read;

use super::own_address;
use super::stream::{Failure, Stream};
use crate::bindings::{
    ECONNREFUSED, ENETUNREACH, ENOBUFS, ETIMEDOUT, IPPROTO_TCP, SO_ERROR, SO_KEEPALIVE, SO_RCVTIMEO, SO_REUSEADDR,
    SOL_SOCKET, TCP_NODELAY,
};
use crate::descriptors::{Outcome, Refusal};
use crate::lock::Lock;
use crate::wait::Wait;

const MOST: usize = 64;
const USUAL_WAIT_MS: c_int = 3000;
const LONGEST_WAIT_MS: u64 = 300_000;
pub const ROOM_TO_RECEIVE: usize = 16 * 1024;

const OPTIONS: [(u32, u32); 4] =
    [(SOL_SOCKET, SO_RCVTIMEO), (SOL_SOCKET, SO_REUSEADDR), (SOL_SOCKET, SO_KEEPALIVE), (IPPROTO_TCP, TCP_NODELAY)];

#[derive(Clone, Copy)]
struct Socket {
    stream: Option<Stream>,
    error: u32,
    options: [c_int; OPTIONS.len()],
}

static SOCKETS: Lock<[Option<Socket>; MOST]> = Lock::new([None; MOST]);

fn on<T>(index: c_int, run: impl FnOnce(&mut Socket) -> T) -> Option<T> {
    let mut sockets = SOCKETS.lock();
    sockets.get_mut(usize::try_from(index).ok()?)?.as_mut().map(run)
}

fn stream(index: c_int) -> Option<Stream> {
    on(index, |socket| socket.stream)?
}

pub fn open() -> Option<c_int> {
    let mut sockets = SOCKETS.lock();
    let index = sockets.iter().position(Option::is_none)?;
    sockets[index] = Some(Socket { stream: None, error: 0, options: [USUAL_WAIT_MS, 0, 0, 0] });
    Some(index as c_int)
}

pub fn connect(index: c_int, to: Address, port: u16) -> Option<()> {
    on(index, |_| ())?;
    let answer = Stream::connect(to, port);
    let before = on(index, |socket| {
        socket.error = match answer {
            Ok(_) => 0,
            Err(Failure::Unreachable) => ENETUNREACH,
            Err(Failure::Refused) => ECONNREFUSED,
            Err(Failure::TimedOut) => ETIMEDOUT,
            Err(Failure::NoRoom) => ENOBUFS,
        };
        core::mem::replace(&mut socket.stream, answer.ok())
    });
    if let Some(unused) = before.unwrap_or(answer.ok()) {
        unused.close();
    }
    before.and(answer.ok()).map(|_| ())
}

pub fn receive(index: c_int, out: &mut [u8], wait: Wait) -> Outcome {
    let Socket { stream, options: [wait_ms, ..], .. } = on(index, |socket| *socket).ok_or(Refusal::Failed)?;
    let Some(stream) = stream else { return Ok(0) };
    let most_ms = match u64::try_from(wait_ms) {
        _ if wait == Wait::GiveUp => 0,
        Ok(ms @ 1..) => ms,
        _ => LONGEST_WAIT_MS,
    };
    match stream.read(out, most_ms) {
        Read::Data(len) => Ok(len),
        Read::End => Ok(0),
        Read::Nothing => Err(Refusal::TryAgain),
    }
}

pub fn send(index: c_int, data: &[u8]) -> Outcome {
    stream(index).and_then(|stream| stream.write(data)).map(|()| data.len()).ok_or(Refusal::Failed)
}

pub fn close(index: c_int) {
    let socket = usize::try_from(index).ok().and_then(|index| SOCKETS.lock().get_mut(index)?.take());
    if let Some(stream) = socket.and_then(|socket| socket.stream) {
        stream.close();
    }
}

fn option(level: c_int, name: c_int) -> Option<usize> {
    OPTIONS.iter().position(|&option| option == (level as u32, name as u32))
}

pub fn option_value(index: c_int, level: c_int, name: c_int) -> Option<c_int> {
    if (level as u32, name as u32) == (SOL_SOCKET, SO_ERROR) {
        return on(index, |socket| core::mem::take(&mut socket.error) as c_int);
    }
    let option = option(level, name)?;
    on(index, |socket| socket.options[option])
}

pub fn set_option(index: c_int, level: c_int, name: c_int, value: c_int) -> Option<()> {
    let option = option(level, name)?;
    on(index, |socket| socket.options[option] = value)
}

pub fn can_read(index: c_int) -> bool {
    on(index, |socket| socket.stream).is_some_and(|stream| stream.is_none_or(Stream::is_readable))
}

pub fn can_write(index: c_int) -> bool {
    stream(index).is_some_and(Stream::is_writable)
}

pub fn unread(index: c_int) -> Option<usize> {
    on(index, |socket| socket.stream).map(|stream| stream.map_or(0, Stream::unread))
}

pub fn own_place(index: c_int) -> Option<(Address, u16)> {
    let stream = on(index, |socket| socket.stream)?;
    Some((own_address(), stream.map_or(0, Stream::own_port)))
}

pub fn peer(index: c_int) -> Option<(Address, u16)> {
    stream(index).and_then(Stream::peer)
}
