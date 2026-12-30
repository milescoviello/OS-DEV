use core::ffi::c_int;
use core::sync::atomic::Ordering::Relaxed;

use super::file::MemoryFile;
use super::kinds::Kind;
use super::programs::add_own;
pub use super::sockets::NoPlace;
use super::sockets::{Socket, State};
use super::*;
use crate::ipc::mailbox::Name;
use crate::ipc::{mailbox, socket};
use crate::memory_files;
use crate::net::Place;
use crate::net::datagrams::Inbox;
use crate::net::stream::{Ends, Stream};
use crate::net::{server, sockets};
use crate::render_node::Buffer;
use abi::{EBADF, EISCONN, ENOBUFS, ENOTSOCK, EOPNOTSUPP};
use net::Address;
use net::wire::Marks;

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

fn kind_of_mailbox(kind: c_int) -> mailbox::Kind {
    const DATAGRAMS: c_int = 2;
    if kind & 0xF == DATAGRAMS { mailbox::Kind::Datagrams } else { mailbox::Kind::Packets }
}

pub fn open(family: c_int, kind: c_int, protocol: c_int) -> c_int {
    const LOCAL: c_int = 1;
    const INTERNET: c_int = 2;
    const INTERNET_6: c_int = 10;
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
    let is_of_6 = family == INTERNET_6;
    let place = (if is_of_6 { Address::ANY_OF_BOTH } else { Address::NONE }, 0);
    let state = match (family, kind & 0xF) {
        (LOCAL, STREAM) => State::Local { end: None },
        (LOCAL, DATAGRAMS | SEQUENCED) => {
            let kind = kind_of_mailbox(kind);
            match mailbox::new(kind) {
                Some(number) => State::Mailbox { number, kind },
                None => return -4,
            }
        }
        (INTERNET | INTERNET_6, STREAM) if matches!(protocol, ANY | TCP) => match sockets::open() {
            Some(socket) => State::Stream { socket, place },
            None => return -4,
        },
        (INTERNET, DATAGRAMS) if protocol == ECHOES => State::Datagrams { place, peer: None, is_echo: true },
        (INTERNET | INTERNET_6, DATAGRAMS) if matches!(protocol, ANY | UDP) => {
            State::Datagrams { place, peer: None, is_echo: false }
        }
        (INTERNET | INTERNET_6, STREAM | DATAGRAMS) => return -5,
        (NETLINK, STREAM..=SEQUENCED) if matches!(protocol, ROUTES | EVENTS) => {
            State::Netlink { number: Process::current().map_or(0, |process| process.id().cast_unsigned()) }
        }
        (NETLINK, STREAM..=SEQUENCED) => return -5,
        (LOCAL | INTERNET | INTERNET_6, _) => return -2,
        _ => return -1,
    };
    let socket = Kind::Socket(Socket::of(state, is_of_6));
    add_own(socket, kind & DOES_NOT_WAIT == 0, kind & ENDS_AT_EXEC != 0).unwrap_or(-3)
}

pub fn accept(number: c_int) -> Result<c_int, Refusal> {
    const MOST_MS: u64 = 10;
    let server = on_socket(number, Socket::server_place).flatten().ok_or(Refusal::Failed)?;
    server::announce(server.1);
    let stream = Stream::accept(server, MOST_MS).ok_or(Refusal::TryAgain)?;
    let place = stream.own_place().unwrap_or(server);
    let is_of_6 = on_socket(number, |server| server.is_of_6).unwrap_or(false);
    let accepted = Socket::of(State::Accepted { stream, place }, is_of_6);
    on_socket(number, |server| accepted.take_options_of(server));
    add_own(Kind::Socket(accepted), true, false).ok_or(Refusal::Failed)
}

pub fn accept_local(number: c_int) -> Result<c_int, Refusal> {
    let accept = |listener: &Socket| listener.is_listening().then(|| listener.accept_local());
    let socket = on_socket(number, accept).flatten().ok_or(Refusal::Failed)?.ok_or(Refusal::TryAgain)?;
    add_own(Kind::Socket(socket), true, false).ok_or(Refusal::Failed)
}

pub fn connect(number: c_int, to: Place) -> Result<(), u32> {
    let wait = own(number).ok_or(EBADF)?.wait();
    match on_socket(number, Socket::state).ok_or(ENOTSOCK)? {
        State::Datagrams { .. } => on_socket(number, |socket| socket.set_peer(Some(to))).flatten().ok_or(ENOBUFS),
        State::Stream { socket, place: (_, port) } => {
            on_socket(number, |own| own.apply_options(Some(to.0)));
            sockets::connect(socket, to, Some(port).filter(|&port| port != 0), wait)
        }
        State::Accepted { .. } => Err(EISCONN),
        _ => Err(EOPNOTSUPP),
    }
}

pub fn forget_peer(number: c_int) -> Option<()> {
    on_socket(number, |socket| socket.set_peer(None))?
}

pub fn local_pair() -> Option<[c_int; 2]> {
    let ends = socket::pair()?.map(|end| Kind::Socket(Socket::new(State::Local { end: Some(end) })));
    add_pair(Process::current()?, ends, true, false)
}

pub fn pair_of_mailboxes(kind: c_int) -> Option<[c_int; 2]> {
    let kind = kind_of_mailbox(kind);
    let ends = mailbox::pair(kind)?.map(|number| Kind::Socket(Socket::new(State::Mailbox { number, kind })));
    add_pair(Process::current()?, ends, true, false)
}

pub fn mailbox(number: c_int) -> Option<u32> {
    on_socket(number, Socket::mailbox)?
}

pub fn accept_mailbox(number: c_int) -> Result<c_int, Refusal> {
    let State::Mailbox { number, kind } = on_socket(number, Socket::state).ok_or(Refusal::Failed)? else {
        return Err(Refusal::Failed);
    };
    let number = mailbox::accept(number).ok_or(Refusal::TryAgain)?;
    add_own(Kind::Socket(Socket::new(State::Mailbox { number, kind })), true, false).ok_or(Refusal::Failed)
}

pub fn files_of(numbers: &[c_int]) -> Option<Vec<Arc<Open>>> {
    let mut files = Vec::new();
    files.try_reserve_exact(numbers.len()).ok()?;
    for &number in numbers {
        files.push(own(number)?);
    }
    Some(files)
}

pub fn keep_file(file: Arc<Open>) -> Option<c_int> {
    add(Process::current()?, file, false)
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

pub fn bind_local(number: c_int, name: &Name) -> Result<(), Refusal> {
    on_socket(number, |socket| socket.bind_local(name)).unwrap_or(Err(Refusal::Failed))
}

pub fn connect_local(number: c_int, name: &Name) -> Result<(), Refusal> {
    on_socket(number, |socket| socket.connect_local(name)).unwrap_or(Err(Refusal::Failed))
}

pub fn own_name(number: c_int) -> Option<Name> {
    on_socket(number, Socket::own_name)?
}

pub fn name_of_peer(number: c_int) -> Option<Name> {
    on_socket(number, Socket::name_of_peer)?
}

pub fn has_local_peer(number: c_int) -> bool {
    on_socket(number, Socket::has_local_peer).unwrap_or(false)
}

pub fn stop_mailbox(number: c_int, ends: Ends) -> Option<()> {
    mailbox::shut_down(mailbox(number)?, !matches!(ends, Ends::Write), !matches!(ends, Ends::Read))
}

pub fn family(number: c_int) -> Option<c_int> {
    on_socket(number, Socket::family_number)
}

pub fn own_place(number: c_int) -> Option<Place> {
    on_socket(number, Socket::own_place)?
}

pub fn peer_of(number: c_int) -> Option<Place> {
    on_socket(number, Socket::peer)?
}

pub fn is_flag_set(number: c_int, level: c_int, option: c_int) -> bool {
    on_socket(number, |socket| socket.is_flag_set(level, option)).unwrap_or(false)
}

pub fn marks_towards(number: c_int, to: Address) -> Marks {
    on_socket(number, |socket| socket.options.lock().marks_towards(to)).unwrap_or(Marks::USUAL)
}

pub fn permissions(number: c_int) -> Option<u32> {
    on_socket(number, |socket| socket.permissions.load(Relaxed))
}

pub fn set_permissions(number: c_int, permissions: u32) -> Option<()> {
    on_socket(number, |socket| socket.permissions.store(permissions, Relaxed))
}

pub fn wants_sender(number: c_int) -> bool {
    on_socket(number, Socket::wants_sender).unwrap_or(false)
}

pub fn program_of_peer(number: c_int) -> Option<c_int> {
    on_socket(number, Socket::program_of_peer)?
}

pub fn get_option(number: c_int, level: c_int, name: c_int, out: &mut [u8]) -> c_int {
    answer(number, |socket| socket.get_option(level, name, out).map(|len| len as c_int))
}

pub fn set_option(number: c_int, level: c_int, name: c_int, value: &[u8]) -> c_int {
    answer(number, |socket| socket.set_option(level, name, value).map(|()| 0))
}

pub fn inbox_to_send_from(number: c_int) -> Option<Inbox> {
    on_socket(number, Socket::inbox_to_send_from)?
}

pub fn option_value(number: c_int, level: c_int, name: c_int) -> Option<c_int> {
    sockets::option_value(stream(number)?, level, name)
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

pub fn bind(number: c_int, place: Place) -> Result<(), NoPlace> {
    on_socket(number, |socket| socket.bind(place)).unwrap_or(Err(NoPlace::NotPossible))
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
