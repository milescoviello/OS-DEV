use core::ffi::{c_int, c_long, c_void};

use capi::export;
use capi::memory::bytes;
use net::Address;
use net::tcp::Read;

use super::settings;
use super::stream::{Failure, Stream};
use crate::bindings::{
    ECONNREFUSED, ENETUNREACH, ENOBUFS, ETIMEDOUT, IPPROTO_TCP, SO_ERROR, SO_KEEPALIVE, SO_RCVTIMEO, SO_REUSEADDR,
    SOL_SOCKET, TCP_NODELAY,
};
use crate::lock::Lock;

const MOST: usize = 64;
const WOULD_WAIT: c_long = -11;
const USUAL_WAIT_MS: c_int = 3000;
const LONGEST_WAIT_MS: u64 = 300_000;
const ROOM_TO_RECEIVE: c_int = 16 * 1024;

const OPTIONS: [(u32, u32); 4] =
    [(SOL_SOCKET, SO_RCVTIMEO), (SOL_SOCKET, SO_REUSEADDR), (SOL_SOCKET, SO_KEEPALIVE), (IPPROTO_TCP, TCP_NODELAY)];

#[derive(Clone, Copy)]
struct Socket {
    uses: u32,
    stream: Option<Stream>,
    error: u32,
    options: [c_int; OPTIONS.len()],
    waits: bool,
}

static SOCKETS: Lock<[Option<Socket>; MOST]> = Lock::new([None; MOST]);

fn on<T>(index: c_int, run: impl FnOnce(&mut Socket) -> T) -> Option<T> {
    let mut sockets = SOCKETS.lock();
    sockets.get_mut(usize::try_from(index).ok()?)?.as_mut().map(run)
}

fn stream(index: c_int) -> Option<Stream> {
    on(index, |socket| socket.stream)?
}

fn open() -> Option<c_int> {
    let mut sockets = SOCKETS.lock();
    let index = sockets.iter().position(Option::is_none)?;
    sockets[index] = Some(Socket { uses: 1, stream: None, error: 0, options: [USUAL_WAIT_MS, 0, 0, 0], waits: true });
    Some(index as c_int)
}

fn connect(index: c_int, to: Address, port: u16) -> Option<()> {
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

fn receive(index: c_int, out: &mut [u8]) -> Option<c_long> {
    let Socket { stream, options: [wait_ms, ..], waits, .. } = on(index, |socket| *socket)?;
    let Some(stream) = stream else { return Some(0) };
    let most_ms = match u64::try_from(wait_ms) {
        _ if !waits => 0,
        Ok(ms @ 1..) => ms,
        _ => LONGEST_WAIT_MS,
    };
    Some(match stream.read(out, most_ms) {
        Read::Data(len) => len as c_long,
        Read::End => 0,
        Read::Nothing => WOULD_WAIT,
    })
}

fn close(index: c_int) {
    let mut sockets = SOCKETS.lock();
    let Some(place) = usize::try_from(index).ok().and_then(|index| sockets.get_mut(index)) else { return };
    let Some(socket) = place else { return };
    socket.uses -= 1;
    if socket.uses > 0 {
        return;
    }
    let stream = socket.stream;
    *place = None;
    drop(sockets);
    if let Some(stream) = stream {
        stream.close();
    }
}

fn option(level: c_int, name: c_int) -> Option<usize> {
    OPTIONS.iter().position(|&option| option == (level as u32, name as u32))
}

fn option_value(index: c_int, level: c_int, name: c_int) -> Option<c_int> {
    if (level as u32, name as u32) == (SOL_SOCKET, SO_ERROR) {
        return on(index, |socket| core::mem::take(&mut socket.error) as c_int);
    }
    let option = option(level, name)?;
    on(index, |socket| socket.options[option])
}

fn status(done: Option<()>) -> c_int {
    if done.is_some() { 0 } else { -1 }
}

fn write_place(out: &mut [u8; 6], Address([a, b, c, d]): Address, port: u16) {
    let [low, high] = port.to_le_bytes();
    *out = [a, b, c, d, low, high];
}

export! {
    fn net_tcp_sock_open() -> c_int { open().unwrap_or(-1) }
    fn net_tcp_sock_bufbytes() -> c_int { ROOM_TO_RECEIVE }
    fn net_tcp_sock_readable(index: c_int) -> c_int {
        on(index, |socket| socket.stream).is_some_and(|stream| stream.is_none_or(Stream::is_readable)).into()
    }
    fn net_tcp_sock_writable(index: c_int) -> c_int { stream(index).is_some_and(Stream::is_writable).into() }
    fn net_tcp_sock_nread(index: c_int) -> c_long {
        on(index, |socket| socket.stream).map_or(-1, |stream| stream.map_or(0, Stream::unread) as c_long)
    }
    fn net_tcp_sock_set_nonblock(index: c_int, on_: c_int) -> c_int {
        status(on(index, |socket| socket.waits = on_ == 0))
    }
    fn net_tcp_sock_ref(index: c_int) { on(index, |socket| socket.uses += 1); }
    fn net_tcp_sock_close(index: c_int) { close(index) }
    fn net_tcp_sock_setopt(index: c_int, level: c_int, name: c_int, value: c_int) -> c_int {
        status(option(level, name).and_then(|option| on(index, |socket| socket.options[option] = value)))
    }
}

export! {
    unsafe fn net_tcp_sock_getopt(index: c_int, level: c_int, name: c_int, value: *mut c_int) -> c_int {
        status(option_value(index, level, name).map(|found| value.write(found)))
    }
    unsafe fn net_tcp_sock_connect(index: c_int, ip: *const u8, port: u16) -> c_int {
        status(connect(index, Address(ip.cast::<[u8; 4]>().read()), port))
    }
    unsafe fn net_tcp_sock_send(index: c_int, data: *const c_void, len: c_int) -> c_long {
        let sent = stream(index).and_then(|stream| stream.write(bytes(data.cast(), len)));
        sent.map_or(-1, |()| len.max(0).into())
    }
    unsafe fn net_tcp_sock_recv(index: c_int, out: *mut c_void, max: c_int) -> c_long {
        receive(index, core::slice::from_raw_parts_mut(out.cast(), max.max(0) as usize)).unwrap_or(-1)
    }
    unsafe fn net_tcp_sock_getname(index: c_int, out: *mut u8) -> c_int {
        let stream = on(index, |socket| socket.stream);
        let own = settings(|settings| settings.own);
        status(stream.map(|stream| write_place(&mut *out.cast(), own, stream.map_or(0, Stream::own_port))))
    }
    unsafe fn net_tcp_sock_getpeer(index: c_int, out: *mut u8) -> c_int {
        status(stream(index).and_then(Stream::peer).map(|(address, port)| write_place(&mut *out.cast(), address, port)))
    }
}
