use core::ffi::c_int;

use net::Address;

use super::file::MemoryFile;
use super::kinds::Kind;
use super::programs::add_own;
pub use super::sockets::NoPort;
use super::sockets::{Place, Socket, State};
use super::*;
use crate::ipc::socket;
use crate::memory_files;
use crate::net::datagrams::{Datagram, Line};
use crate::net::stream::{Ends, Stream};
use crate::net::{server, sockets};
use crate::render_node::Buffer;
use abi::{EBADF, EISCONN, ENOBUFS, ENOTSOCK, EOPNOTSUPP};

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

pub fn open(family: c_int, kind: c_int, protocol: c_int) -> c_int {
    const LOCAL: c_int = 1;
    const INTERNET: c_int = 2;
    const STREAM: c_int = 1;
    const DATAGRAMS: c_int = 2;
    const ANY: c_int = 0;
    const ECHOES: c_int = 1;
    const TCP: c_int = 6;
    const UDP: c_int = 17;
    const NETLINK: c_int = 16;
    const SEQUENCED: c_int = 5;
    const ROUTES: c_int = 0;
    const EVENTS: c_int = 15;
    let state = match (family, kind & 0xF) {
        (LOCAL, STREAM | DATAGRAMS) => State::Local { end: None },
        (INTERNET, STREAM) if matches!(protocol, ANY | TCP) => match sockets::open() {
            Some(socket) => State::Stream { socket, port: 0 },
            None => return -4,
        },
        (INTERNET, DATAGRAMS) if matches!(protocol, ANY | UDP | ECHOES) => {
            State::Datagrams { port: 0, peer: None, is_echo: protocol == ECHOES }
        }
        (INTERNET, STREAM | DATAGRAMS) => return -5,
        (NETLINK, STREAM..=SEQUENCED) if matches!(protocol, ROUTES | EVENTS) => {
            State::Netlink { number: Process::current().map_or(0, |process| process.id().cast_unsigned()) }
        }
        (NETLINK, STREAM..=SEQUENCED) => return -5,
        (LOCAL | INTERNET, _) => return -2,
        _ => return -1,
    };
    let socket = Kind::Socket(Socket::new(state));
    add_own(socket, kind & DOES_NOT_WAIT == 0, kind & ENDS_AT_EXEC != 0).unwrap_or(-3)
}

pub fn accept(number: c_int) -> Result<c_int, Refusal> {
    const MOST_MS: u64 = 10;
    let port = on_socket(number, Socket::server_port).flatten().ok_or(Refusal::Failed)?;
    server::announce(port);
    let stream = Stream::accept(port, MOST_MS).ok_or(Refusal::TryAgain)?;
    add_own(Kind::Socket(Socket::new(State::Accepted { stream, port })), true, false).ok_or(Refusal::Failed)
}

pub fn accept_local(number: c_int) -> Result<c_int, Refusal> {
    let accept = |listener: &Socket| listener.is_listening().then(|| listener.accept_local());
    let socket = on_socket(number, accept).flatten().ok_or(Refusal::Failed)?.ok_or(Refusal::TryAgain)?;
    add_own(Kind::Socket(socket), true, false).ok_or(Refusal::Failed)
}

pub fn connect(number: c_int, to: (Address, u16)) -> Result<(), u32> {
    let wait = own(number).ok_or(EBADF)?.wait();
    match on_socket(number, Socket::state).ok_or(ENOTSOCK)? {
        State::Datagrams { .. } => on_socket(number, |socket| socket.set_peer(to)).flatten().ok_or(ENOBUFS),
        State::Stream { socket, .. } => sockets::connect(socket, to.0, to.1, wait),
        State::Accepted { .. } => Err(EISCONN),
        _ => Err(EOPNOTSUPP),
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
    keep(end, socket::receive_file(end)?)
}

fn keep(end: c_int, open: Arc<Open>) -> Option<c_int> {
    let number = add(Process::current()?, open.clone(), false);
    if number.is_none() {
        socket::put_file_back(end, open);
    }
    number
}

pub fn receive_shared_memory_file(end: c_int) -> Result<memory_files::File, &'static str> {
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

pub fn receive_graphics_buffer(end: c_int) -> Option<Arc<Buffer>> {
    match &socket::receive_file(end)?.kind {
        Kind::Buffer(buffer) => Some(buffer.0.clone()),
        _ => None,
    }
}

pub fn send_memory_file(end: c_int, name: &[u8], data: &[u8]) -> Option<()> {
    let file = MemoryFile::new(memory_files::File::new(name)?);
    file.file().write(0, data)?;
    socket::send_file(end, Open::new(Kind::Memory(file), true))
}

pub fn next_answer(number: c_int, stays: bool) -> Option<Vec<u8>> {
    on_socket(number, |socket| socket.next_answer(stays))?
}

pub fn receive_from(number: c_int, out: &mut [u8], waits: bool) -> Option<Result<(usize, Place), Refusal>> {
    Some(receive_datagram(number, waits)?.map(|datagram| {
        let len = datagram.data.len().min(out.len());
        out[..len].copy_from_slice(&datagram.data[..len]);
        (len, (datagram.from, datagram.from_port))
    }))
}

pub fn receive_datagram(number: c_int, waits: bool) -> Option<Result<Datagram, Refusal>> {
    let open = own(number)?;
    let (wait, line) = match &open.kind {
        Kind::Socket(socket) => (open.wait(), socket.line()?),
        _ => return None,
    };
    drop(open);
    Some(transfer::receive_datagram(line, if waits { wait } else { Wait::GiveUp }))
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

pub fn line_to_send_from(number: c_int) -> Option<Line> {
    on_socket(number, Socket::line_to_send_from)?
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

pub fn shut_down(number: c_int, ends: Ends) -> Option<()> {
    on_socket(number, |socket| socket.shut_down(ends))?
}

pub fn stop_local(number: c_int, how: c_int) -> bool {
    local_end(number).is_some_and(|end| socket::stop(end, how) == 0)
}

pub fn pass_file(number: c_int, file: c_int) -> Option<()> {
    send_file(local_end(number)?, file)
}

pub fn take_read_file(number: c_int) -> Option<c_int> {
    let end = local_end(number)?;
    keep(end, socket::receive_read_file(end)?)
}

pub fn has_read_file(number: c_int) -> bool {
    local_end(number).is_some_and(socket::has_read_file)
}

pub fn drop_read_files(number: c_int) {
    let Some(end) = local_end(number) else { return };
    while let Some(file) = socket::receive_read_file(end) {
        drop(file);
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
