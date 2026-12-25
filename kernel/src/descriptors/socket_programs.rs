use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};

use capi::export;
use capi::memory::{bytes, slice, slice_mut, text};
use net::Address;

use super::file::MemoryFile;
use super::kinds::Kind;
use super::programs::{add_own, code, number, status};
use super::sockets::{NoPort, Socket, State};
use super::*;
use crate::ipc::socket;
use crate::net::{server, sockets};
use crate::{log, memory_files};

const TRY_AGAIN: c_int = -11;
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

fn new_socket(family: c_int, kind: c_int) -> c_int {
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

fn accept(number: c_int) -> Option<c_int> {
    const MOST_MS: u64 = 10;
    let port = on_socket(number, Socket::server_port)??;
    let Some(stream) = server::accept(port, MOST_MS) else { return Some(TRY_AGAIN) };
    add_own(Kind::Socket(Socket::new(State::Accepted { stream, port })), true, false)
}

fn accept_local(number: c_int) -> Option<c_int> {
    let open = own(number)?;
    let Kind::Socket(listener) = &open.kind else { return None };
    if !listener.is_listening() {
        return None;
    }
    let Some(socket) = listener.accept_local() else { return Some(TRY_AGAIN) };
    add_own(Kind::Socket(socket), open.waits(), false)
}

fn connect(number: c_int, to: (Address, u16)) -> Option<()> {
    match on_socket(number, Socket::state)? {
        State::Datagrams { .. } => on_socket(number, |socket| socket.set_peer(to))?,
        State::Stream { socket, .. } => sockets::connect(socket, to.0, to.1),
        _ => None,
    }
}

fn local_pair() -> Option<[c_int; 2]> {
    let ends = socket::pair()?.map(|end| Kind::Socket(Socket::new(State::Local { end: Some(end) })));
    add_pair(Process::current()?, ends, true, false)
}

fn send_file(end: c_int, number: c_int) -> Option<()> {
    socket::send_file(end, own(number)?)
}

fn receive_file(end: c_int) -> Option<c_int> {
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

/// # Safety
/// `out` has room for an address, and `port` can be written to.
unsafe fn write_place(place: Option<(Address, u16)>, out: *mut u8, port: *mut u16) -> c_int {
    let Some((Address(address), own_port)) = place else { return -1 };
    // SAFETY: passed on to the caller.
    unsafe {
        out.cast::<[u8; 4]>().write(address);
        port.write_unaligned(own_port);
    }
    0
}

/// # Safety
/// `out` has room for an address and a port.
unsafe fn write_packed_place(place: Option<(Address, u16)>, out: *mut u8) -> c_int {
    // SAFETY: passed on to the caller.
    unsafe { write_place(place, out, out.add(4).cast()) }
}

export! {
    fn app_socket(family: c_int, kind: c_int) -> c_int { new_socket(family, kind) }
    fn app_fd_port(number: c_int) -> c_long { on_socket(number, Socket::port).unwrap_or(0).into() }
    fn app_inet_bind(number: c_int, port: u16) -> c_int {
        match on_socket(number, |socket| socket.bind(port)) {
            Some(Ok(port)) => port.into(),
            Some(Err(NoPort::Taken)) => -2,
            Some(Err(NoPort::Unavailable)) | None => -1,
        }
    }
    fn app_sock_bind(number: c_int, port: c_int) -> c_int {
        let port = u16::try_from(port).ok().filter(|&port| port != 0);
        let bind = |port| on_socket(number, |socket| socket.use_port(port))?;
        status(port.and_then(bind))
    }
    fn app_inet_listen(number: c_int, _backlog: c_int) -> c_int { status(on_socket(number, Socket::listen).flatten()) }
    fn app_inet_accept(number_: c_int) -> c_int { number(accept(number_)) }
    fn app_unix_listen(number: c_int) -> c_int { status(on_socket(number, Socket::listen_local).flatten()) }
    fn app_unix_accept(number_: c_int) -> c_int { number(accept_local(number_)) }
    fn app_unix_shutdown(number: c_int, how: c_int) -> c_int { local_end(number).map_or(-1, |end| socket::stop(end, how)) }
    fn app_unix_txroom(number: c_int) -> c_int {
        local_end(number).and_then(socket::room_to_write).map_or(-1, |room| room as c_int)
    }
    fn app_unix_send_fd(socket: c_int, number: c_int) -> c_int {
        status(local_end(socket).and_then(|end| send_file(end, number)))
    }
    fn app_unix_recv_fd(socket: c_int) -> c_int { number(local_end(socket).and_then(receive_file)) }
    fn app_unix_peek_fd(socket: c_int) -> c_int { status(local_end(socket).filter(|&end| socket::has_file(end)).map(|_| ())) }
    fn app_scm_send(end: c_int, number: c_int) -> c_int { status(send_file(end, number)) }
    fn app_scm_recv(end: c_int) -> c_int { number(receive_file(end)) }
    fn app_scm_capacity() -> c_int { socket::room_for_files() as c_int }
    fn app_setsockopt(number: c_int, level: c_int, name: c_int, value: c_int) -> c_int {
        status(stream(number).and_then(|socket| sockets::set_option(socket, level, name, value)))
    }
}

export! {
    unsafe fn app_unix_bind(number: c_int, path: *const c_char) -> c_int {
        status(on_socket(number, |socket| socket.bind_local(text(path))).flatten())
    }
    unsafe fn app_unix_connect(number: c_int, path: *const c_char) -> c_int {
        status(on_socket(number, |socket| socket.connect_local(text(path))).flatten())
    }
    unsafe fn app_unix_socketpair(out: *mut c_int) -> c_int {
        status(local_pair().map(|numbers| out.cast::<[c_int; 2]>().write(numbers)))
    }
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
    unsafe fn app_connect(number: c_int, to: *const u8, port: c_int) -> c_int {
        status(connect(number, (Address(to.cast::<[u8; 4]>().read()), port as u16)))
    }
    unsafe fn app_sendto(number: c_int, to: *const u8, port: c_int, data: *const c_void, len: c_int) -> c_long {
        let Some(own_port) = on_socket(number, Socket::port_to_send_from).flatten() else { return -1 };
        let to = (Address(to.cast::<[u8; 4]>().read()), port as u16);
        code(transfer::send_to(own_port, to, bytes(data.cast(), len)))
    }
    unsafe fn app_recvfrom(number: c_int, out: *mut c_void, most: c_int, from: *mut u8, from_port: *mut u16) -> c_long {
        let Some(open) = own(number) else { return -1 };
        let (wait, port) = match &open.kind {
            Kind::Socket(socket) if socket.is_for_datagrams() && socket.port() != 0 => (open.wait(), socket.port()),
            _ => return -1,
        };
        drop(open);
        let received = transfer::receive_from(port, wait, slice_mut(out.cast(), most.max(0) as usize));
        code(received.map(|(len, place)| {
            if !from.is_null() && !from_port.is_null() {
                write_place(Some(place), from, from_port);
            }
            len
        }))
    }
    unsafe fn app_getsockopt(number: c_int, level: c_int, name: c_int, value: *mut c_int) -> c_int {
        let found = stream(number).and_then(|socket| sockets::option_value(socket, level, name));
        status(found.map(|found| value.write(found)))
    }
    unsafe fn app_getsockname(number: c_int, out: *mut u8) -> c_int {
        write_packed_place(stream(number).and_then(sockets::own_place), out)
    }
    unsafe fn app_getpeername(number: c_int, out: *mut u8) -> c_int {
        write_packed_place(stream(number).and_then(sockets::peer), out)
    }
    unsafe fn app_sock_localaddr(number: c_int, out: *mut u8, port: *mut u16) -> c_int {
        write_place(on_socket(number, Socket::own_place).flatten(), out, port)
    }
    unsafe fn app_sock_peeraddr(number: c_int, out: *mut u8, port: *mut u16) -> c_int {
        write_place(on_socket(number, Socket::peer).flatten(), out, port)
    }
    unsafe fn app_sock_getopt(number: c_int, level: c_int, name: c_int, out: *mut c_void, most: c_int) -> c_int {
        const FAULT: c_int = -14;
        if out.is_null() {
            return FAULT;
        }
        let out = slice_mut(out.cast(), most.max(0) as usize);
        answer(number, |socket| socket.get_option(level, name, out).map(|len| len as c_int))
    }
    unsafe fn app_sock_setopt(number: c_int, level: c_int, name: c_int, value: *const c_void, len: c_int) -> c_int {
        let value = if value.is_null() { &[] } else { bytes(value.cast(), len) };
        answer(number, |socket| socket.set_option(level, name, value).map(|()| 0))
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
