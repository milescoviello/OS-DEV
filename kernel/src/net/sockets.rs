use core::ffi::c_int;

use net::tcp::{Close, Read};

use super::Place;
use super::stream::{Ends, Failure, Stream, Wishes};
use crate::descriptors::{HAS_FAILED, HUNG_UP, Outcome, Refusal};
use crate::lock::Lock;
use crate::wait::Wait;
use abi::{
    EADDRNOTAVAIL, EALREADY, EBADF, ECONNREFUSED, ECONNRESET, EINPROGRESS, EISCONN, ENETUNREACH, ENOBUFS, ETIMEDOUT,
    IPPROTO_TCP, SO_ERROR, SO_KEEPALIVE, SO_RCVTIMEO, SO_REUSEADDR, SOL_SOCKET, TCP_NODELAY,
};

const MOST: usize = 2048;
const USUAL_WAIT_MS: c_int = 3000;
const LONGEST_WAIT_MS: u64 = 300_000;
pub const ROOM_TO_RECEIVE: usize = 16 * 1024;

const OPTIONS: [(u32, u32); 4] =
    [(SOL_SOCKET, SO_RCVTIMEO), (SOL_SOCKET, SO_REUSEADDR), (SOL_SOCKET, SO_KEEPALIVE), (IPPROTO_TCP, TCP_NODELAY)];

#[derive(Clone, Copy)]
struct Socket {
    stream: Option<Stream>,
    own_place: Option<Place>,
    is_connecting: bool,
    error: Option<Failure>,
    wishes: Wishes,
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
    sockets[index] = Some(Socket {
        stream: None,
        own_place: None,
        is_connecting: false,
        error: None,
        wishes: Wishes::default(),
        options: [USUAL_WAIT_MS, 0, 0, 0],
    });
    Some(index as c_int)
}

pub fn number(failure: Failure) -> u32 {
    match failure {
        Failure::Unreachable => ENETUNREACH,
        Failure::Refused => ECONNREFUSED,
        Failure::TimedOut => ETIMEDOUT,
        Failure::NoRoom => ENOBUFS,
        Failure::PortIsUsed => EADDRNOTAVAIL,
        Failure::Reset => ECONNRESET,
    }
}

impl From<Failure> for Refusal {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Unreachable => Self::Unreachable,
            Failure::Refused => Self::NobodyThere,
            Failure::TimedOut => Self::TimedOut,
            Failure::Reset => Self::IsReset,
            Failure::NoRoom | Failure::PortIsUsed => Self::PeerIsGone,
        }
    }
}

fn fail(index: c_int, failure: Failure) -> u32 {
    let stream = on(index, |socket| {
        (socket.error, socket.is_connecting, socket.own_place) = (Some(failure), false, None);
        socket.stream.take()
    });
    if let Some(stream) = stream.flatten() {
        stream.close();
    }
    number(failure)
}

pub fn take_error(index: c_int) -> c_int {
    take_failure(index).map_or(0, number) as c_int
}

fn take_failure(index: c_int) -> Option<Failure> {
    _ = finish(index);
    let (kept, stream) = on(index, |socket| (socket.error.take(), socket.stream))?;
    kept.or_else(|| stream?.take_failure())
}

fn finish(index: c_int) -> Result<(), u32> {
    let Socket { stream, is_connecting, .. } = on(index, |socket| *socket).ok_or(EBADF)?;
    let Some(stream) = stream.filter(|_| is_connecting) else { return Ok(()) };
    stream.answer().ok_or(EALREADY)?.map_err(|failure| fail(index, failure))?;
    on(index, |socket| socket.is_connecting = false).ok_or(EBADF)
}

pub fn connect(index: c_int, to: Place, own_port: Option<u16>, wait: Wait) -> Result<(), u32> {
    let Socket { stream, is_connecting, wishes, .. } = on(index, |socket| *socket).ok_or(EBADF)?;
    if stream.is_some() {
        return if is_connecting { finish(index) } else { Err(EISCONN) };
    }
    let stream = Stream::start(to, own_port, wishes).map_err(|failure| fail(index, failure))?;
    let own_place = stream.own_place();
    let is_first = on(index, |socket| {
        let is_first = socket.stream.is_none();
        if is_first {
            (socket.stream, socket.is_connecting, socket.error) = (Some(stream), true, None);
            socket.own_place = own_place;
        }
        is_first
    });
    if is_first != Some(true) {
        stream.close();
        return Err(EALREADY);
    }
    stream.keep();
    if wait == Wait::GiveUp {
        return Err(EINPROGRESS);
    }
    match stream.wait_for_answer() {
        Err(failure) => Err(fail(index, failure)),
        Ok(()) => finish(index),
    }
}

pub fn receive(index: c_int, out: &mut [u8], wait: Wait, limit_ms: Option<u64>, stays: bool) -> Outcome {
    _ = finish(index);
    let Socket { stream, options: [wait_ms, ..], .. } = on(index, |socket| *socket).ok_or(Refusal::Failed)?;
    let Some(stream) = stream else { return Err(take_failure(index).map_or(Refusal::NotConnected, Refusal::from)) };
    let most_ms = match u64::try_from(wait_ms) {
        _ if wait == Wait::GiveUp => 0,
        _ if let Some(limit_ms) = limit_ms => limit_ms,
        Ok(ms @ 1..) => ms,
        _ => LONGEST_WAIT_MS,
    };
    receive_on(stream, out, most_ms, stays)
}

pub fn receive_on(stream: Stream, out: &mut [u8], most_ms: u64, stays: bool) -> Outcome {
    match stream.take(out, most_ms, stays) {
        Read::Data(len) => Ok(len),
        Read::End => stream.take_failure().map_or(Ok(0), |failure| Err(failure.into())),
        Read::Nothing => Err(Refusal::TryAgain),
    }
}

pub fn send(index: c_int, data: &[u8], wait: Wait) -> Outcome {
    if finish(index) == Err(EALREADY) {
        return Err(Refusal::TryAgain);
    }
    match stream(index) {
        Some(stream) => send_on(stream, data, wait),
        None => Err(take_failure(index).map_or(Refusal::PeerIsGone, Refusal::from)),
    }
}

pub fn send_on(stream: Stream, data: &[u8], wait: Wait) -> Outcome {
    match stream.write_as(data, wait) {
        Some(0) if !data.is_empty() => Err(Refusal::TryAgain),
        written => written.ok_or_else(|| stream.take_failure().map_or(Refusal::PeerIsGone, Refusal::from)),
    }
}

pub fn largest_segment(index: c_int) -> Option<u16> {
    stream(index).map(Stream::largest_segment)
}

pub fn obey(index: c_int, wishes: Wishes) {
    if let Some(stream) = on(index, |socket| {
        socket.wishes = wishes;
        socket.stream
    })
    .flatten()
    {
        stream.obey(wishes);
    }
}

pub fn shut_down(index: c_int, ends: Ends) -> Option<()> {
    stream(index).map(|stream| stream.shut_down(ends))
}

pub fn close(index: c_int, how: Close) {
    let socket = usize::try_from(index).ok().and_then(|index| SOCKETS.lock().get_mut(index)?.take());
    if let Some(stream) = socket.and_then(|socket| socket.stream) {
        stream.close_as(how);
    }
}

fn option(level: c_int, name: c_int) -> Option<usize> {
    OPTIONS.iter().position(|&option| option == (level as u32, name as u32))
}

pub fn option_value(index: c_int, level: c_int, name: c_int) -> Option<c_int> {
    if (level as u32, name as u32) == (SOL_SOCKET, SO_ERROR) {
        return Some(take_error(index));
    }
    let option = option(level, name)?;
    on(index, |socket| socket.options[option])
}

pub fn set_option(index: c_int, level: c_int, name: c_int, value: c_int) -> Option<()> {
    let option = option(level, name)?;
    on(index, |socket| socket.options[option] = value)
}

pub fn can_read(index: c_int) -> bool {
    let Some((stream, error)) = on(index, |socket| (socket.stream, socket.error)) else { return false };
    stream.map_or(error.is_some(), Stream::is_readable)
}

pub fn can_write(index: c_int) -> bool {
    on(index, |socket| socket.stream).is_some_and(|stream| stream.is_none_or(Stream::is_writable))
}

pub fn ended(index: c_int) -> u32 {
    let Some((stream, error)) = on(index, |socket| (socket.stream, socket.error)) else { return HUNG_UP };
    stream.map_or(HUNG_UP, Stream::ended) | if error.is_none() { 0 } else { HAS_FAILED }
}

pub fn has_stream(index: c_int) -> bool {
    stream(index).is_some()
}

pub fn times_arrived(index: c_int) -> u32 {
    stream(index).map_or(0, Stream::times_arrived)
}

pub fn unread(index: c_int) -> Option<usize> {
    on(index, |socket| socket.stream).map(|stream| stream.map_or(0, Stream::unread))
}

pub fn own_place(index: c_int) -> Option<Place> {
    on(index, |socket| socket.own_place)?
}

pub fn peer(index: c_int) -> Option<Place> {
    stream(index).and_then(Stream::peer)
}
