use core::ffi::{c_char, c_int, c_ulong, c_void};

use capi::export;
use capi::memory::{slice, text};
use net::Address;

use super::file::MemoryFile;
use super::kinds::Kind;
use super::programs::{add_own, status};
pub use super::sockets::NoPort;
use super::sockets::{Place, Socket, State};
use super::*;
use crate::ipc::socket;
use crate::net::datagrams::Datagram;
use crate::net::{server, sockets};
use crate::{log, memory_files};

const DOES_NOT_WAIT: c_int = 0x800;
const ENDS_AT_EXEC: c_int = 0x8_0000;

fn on_socket<T>(number: c_int, run: impl FnOnce(&Socket) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::Socket(socket) => Some(run(socket)),
        _ => None,
    }
}

fn stream(number: c_int) -> Option<c_int> {
    on_socket(number, Socket::stream)?
}

fn local_end(number: c_int) -> Option<c_int> {
    on_socket(number, Socket::local_end)?
}

pub fn open(family: c_int, kind: c_int) -> c_int {
    const LOCAL: c_int = 1;
    const INTERNET: c_int = 2;
    const STREAM: c_int = 1;
    const DATAGRAMS: c_int = 2;
    let state = match (family, kind & 0xF) {
        (LOCAL, STREAM | DATAGRAMS) => State::Local { end: None },
        (INTERNET, STREAM) => match sockets::open() {
            Some(socket) => State::Stream { socket, port: 0 },
            None => return -4,
        },
        (INTERNET, DATAGRAMS) => State::Datagrams { port: 0, peer: None },
        (LOCAL | INTERNET, _) => return -2,
        _ => return -1,
    };
    let socket = Kind::Socket(Socket::new(state));
    add_own(socket, kind & DOES_NOT_WAIT == 0, kind & ENDS_AT_EXEC != 0).unwrap_or(-3)
}

pub fn accept(number: c_int) -> Result<c_int, Refusal> {
    const MOST_MS: u64 = 10;
    let port = on_socket(number, Socket::server_port).flatten().ok_or(Refusal::Failed)?;
    let stream = server::accept(port, MOST_MS).ok_or(Refusal::TryAgain)?;
    add_own(Kind::Socket(Socket::new(State::Accepted { stream, port })), true, false).ok_or(Refusal::Failed)
}

pub fn accept_local(number: c_int) -> Result<c_int, Refusal> {
    let accept = |listener: &Socket| listener.is_listening().then(|| listener.accept_local());
    let socket = on_socket(number, accept).flatten().ok_or(Refusal::Failed)?.ok_or(Refusal::TryAgain)?;
    add_own(Kind::Socket(socket), true, false).ok_or(Refusal::Failed)
}

pub fn connect(number: c_int, to: (Address, u16)) -> Option<()> {
    match on_socket(number, Socket::state)? {
        State::Datagrams { .. } => on_socket(number, |socket| socket.set_peer(to))?,
        State::Stream { socket, .. } => sockets::connect(socket, to.0, to.1),
        _ => None,
    }
}

pub fn local_pair() -> Option<[c_int; 2]> {
    let ends = socket::pair()?.map(|end| Kind::Socket(Socket::new(State::Local { end: Some(end) })));
    add_pair(Process::current()?, ends, true, false)
}

pub fn send_file(end: c_int, number: c_int) -> Option<()> {
    socket::send_file(end, own(number)?)
}

pub fn receive_file(end: c_int) -> Option<c_int> {
    let process = Process::current()?;
    let open = socket::receive_file(end)?;
    let number = add(process, open.clone(), false);
    if number.is_none() {
        socket::put_file_back(end, open);
    }
    number
}

fn receive_shared_memory_file(end: c_int) -> Result<memory_files::File, &'static str> {
    let open = socket::receive_file(end).ok_or("no descriptor came with it")?;
    let file = match &open.kind {
        Kind::Memory(file) if file.file().info().room > 0 => {
            file.file().share();
            Ok(file.file())
        }
        Kind::Memory(_) => Err("the file is empty"),
        _ => Err("it is not a file in memory"),
    };
    if file.is_err() {
        socket::put_file_back(end, open);
    }
    file
}

fn send_memory_file(end: c_int, name: &[u8], data: &[u8]) -> Option<()> {
    let file = MemoryFile::new(memory_files::File::new(name)?);
    file.file().write(0, data)?;
    socket::send_file(end, Open::new(Kind::Memory(file), true))
}

pub fn receive_from(number: c_int, out: &mut [u8]) -> Option<Result<(usize, Place), Refusal>> {
    Some(receive_datagram(number, true)?.map(|datagram| {
        let len = datagram.data.len().min(out.len());
        out[..len].copy_from_slice(&datagram.data[..len]);
        (len, (datagram.from, datagram.from_port))
    }))
}

pub fn receive_datagram(number: c_int, waits: bool) -> Option<Result<Datagram, Refusal>> {
    let open = own(number)?;
    let (wait, port) = match &open.kind {
        Kind::Socket(socket) if socket.is_for_datagrams() && socket.port() != 0 => (open.wait(), socket.port()),
        _ => return None,
    };
    drop(open);
    Some(transfer::receive_datagram(port, if waits { wait } else { Wait::GiveUp }))
}

pub fn bind_local(number: c_int, path: &[u8]) -> Option<()> {
    on_socket(number, |socket| socket.bind_local(path))?
}

pub fn connect_local(number: c_int, path: &[u8]) -> Option<()> {
    on_socket(number, |socket| socket.connect_local(path))?
}

pub fn own_place_of(number: c_int) -> Option<Place> {
    on_socket(number, Socket::own_place)?
}

pub fn peer_of(number: c_int) -> Option<Place> {
    on_socket(number, Socket::peer)?
}

pub fn get_option(number: c_int, level: c_int, name: c_int, out: &mut [u8]) -> c_int {
    answer(number, |socket| socket.get_option(level, name, out).map(|len| len as c_int))
}

pub fn set_option(number: c_int, level: c_int, name: c_int, value: &[u8]) -> c_int {
    answer(number, |socket| socket.set_option(level, name, value).map(|()| 0))
}

pub fn port_to_send_from(number: c_int) -> Option<u16> {
    on_socket(number, Socket::port_to_send_from)?
}

pub fn option_value(number: c_int, level: c_int, name: c_int) -> Option<c_int> {
    sockets::option_value(stream(number)?, level, name)
}

pub fn own_place(number: c_int) -> Option<Place> {
    sockets::own_place(stream(number)?)
}

pub fn peer(number: c_int) -> Option<Place> {
    sockets::peer(stream(number)?)
}

pub fn send_from(number: c_int, port: c_int) -> Option<()> {
    let port = u16::try_from(port).ok().filter(|&port| port != 0)?;
    on_socket(number, |socket| socket.use_port(port))?
}

pub fn set_number_option(number: c_int, level: c_int, name: c_int, value: c_int) -> Option<()> {
    sockets::set_option(stream(number)?, level, name, value)
}

pub fn bind(number: c_int, port: u16) -> Result<u16, NoPort> {
    on_socket(number, |socket| socket.bind(port)).unwrap_or(Err(NoPort::Unavailable))
}

pub fn listen(number: c_int) -> Option<()> {
    on_socket(number, Socket::listen)?
}

pub fn listen_local(number: c_int) -> Option<()> {
    on_socket(number, Socket::listen_local)?
}

pub fn stop_local(number: c_int, how: c_int) -> bool {
    local_end(number).is_some_and(|end| socket::stop(end, how) == 0)
}

pub fn room_to_write(number: c_int) -> Option<usize> {
    socket::room_to_write(local_end(number)?)
}

pub fn pass_file(number: c_int, file: c_int) -> Option<()> {
    send_file(local_end(number)?, file)
}

pub fn take_file(number: c_int) -> Option<c_int> {
    receive_file(local_end(number)?)
}

pub fn has_file(number: c_int) -> bool {
    local_end(number).is_some_and(socket::has_file)
}

export! {
    unsafe fn app_scm_take_memfd_idx(
        end: c_int, start: *mut *mut c_void, size: *mut c_ulong, index: *mut c_int,
    ) -> c_int {
        match receive_shared_memory_file(end) {
            Ok(file) => {
                let info = file.info();
                start.write(info.start.cast());
                size.write(if info.size > 0 { info.size } else { info.room });
                index.write(file.index());
                0
            }
            Err(why) => {
                log!("[scm] no shared memory for end {end}: {why}");
                -1
            }
        }
    }
    unsafe fn app_scm_give_kernel_memfd(end: c_int, name: *const c_char, data: *const c_void, len: c_ulong) -> c_int {
        status(send_memory_file(end, text(name), slice(data.cast(), len as usize)))
    }
}

fn answer(number: c_int, run: impl FnOnce(&Socket) -> Result<c_int, c_int>) -> c_int {
    const NOT_OPEN: c_int = -9;
    const NOT_A_SOCKET: c_int = -88;
    if own(number).is_none() {
        return NOT_OPEN;
    }
    on_socket(number, run).unwrap_or(Err(NOT_A_SOCKET)).unwrap_or_else(|error| error)
}
