use alloc::vec::Vec;
use core::ffi::c_int;

use net::Address;

use super::descriptors::{length, set_flags, write_some};
use super::errors::*;
use super::files::{CLOSE_AT_EXEC, DO_NOT_WAIT};
use super::local_sockets::{self, read_name, write_name_if_wanted};
use super::permissions::check_can;
use super::{Arguments, calls};
use crate::descriptors::programs::{Sort, State, is_only_a_place, sort, waits};
use crate::descriptors::socket_programs::NoPlace;
use crate::descriptors::{Refusal, socket_programs as own, transfer};
use crate::ipc::mailbox::{self, Message};
use crate::lock::with_interrupts;
pub use crate::net::Place;
use crate::net::stream::Ends;
use crate::processes::capabilities::Capability::{UseFirstPorts, UseRawPackets};
use crate::processes::identity;
use crate::wait::is_interrupted;
use crate::{log, task, user};
use abi::{EALREADY, EINPROGRESS, SO_ERROR, SOL_SOCKET};

const NO_FAMILY: u16 = 0;
const LOCAL: u16 = 1;
pub const INTERNET: u16 = 2;
const NETLINK: u16 = net::netlink::FAMILY;
pub const NETLINK_SIZE: u32 = 12;
pub const INTERNET_SIZE: u32 = 16;
pub const JUST_TRIES: u64 = 0x40;
pub const PEEKS: u64 = 0x2;
pub const WHOLE_LENGTH: u64 = 0x20;
/// A connection that fails says so itself, and no other errors are kept, so this queue is always empty.
pub const ASKS_FOR_ERRORS: u64 = 0x2000;

pub type InternetAddress = [u8; INTERNET_SIZE as usize];

pub const fn netlink_address(number: u32) -> [u8; NETLINK_SIZE as usize] {
    let [family, _] = NETLINK.to_le_bytes();
    let [a, b, c, d] = number.to_le_bytes();
    [family, 0, 0, 0, a, b, c, d, 0, 0, 0, 0]
}

pub fn is_netlink(number: c_int) -> bool {
    matches!(sort(number), Some(Sort::Socket(State::Netlink { .. })))
}

pub fn internet_address((Address([a, b, c, d]), port): Place) -> InternetAddress {
    let ([family, _], [high, low]) = (INTERNET.to_le_bytes(), port.to_be_bytes());
    [family, 0, high, low, a, b, c, d, 0, 0, 0, 0, 0, 0, 0, 0]
}

pub fn place([_, _, high, low, a, b, c, d]: [u8; 8]) -> Place {
    (Address([a, b, c, d]), u16::from_be_bytes([high, low]))
}

fn open(a: &Arguments) -> Result<c_int, Errno> {
    const KIND: c_int = 0xF;
    const WHOLE_PACKETS: c_int = 3;
    let (family, kind) = (a.int(0), a.int(1));
    if kind & KIND == WHOLE_PACKETS && family != c_int::from(NETLINK) {
        check_can(a.process()?, UseRawPackets)?;
    }
    let error = match own::open(family, kind, a.int(2)) {
        number if number >= 0 => return Ok(number),
        -2 => ESOCKTNOSUPPORT,
        -3 => EMFILE,
        -4 => ENOBUFS,
        -5 => EPROTONOSUPPORT,
        _ => EAFNOSUPPORT,
    };
    log!("[linux] socket({family}, {kind:#x}) was refused: {error:?}");
    Err(error)
}

fn family(a: &Arguments) -> Result<u16, Errno> {
    a.read(1).map(u16::from_le_bytes)
}

/// An address of another kind than the socket is refused before it is looked at any further.
fn check_address(a: &Arguments) -> Result<(), Errno> {
    const LONGEST: usize = 128;
    state(a.int(0))?;
    let (own, len) = (own::family(a.int(0)).ok_or(EBADF)?, a.int(2));
    let least = if own == c_int::from(INTERNET) { INTERNET_SIZE as usize } else { size_of::<u16>() };
    if !usize::try_from(len).is_ok_and(|len| (least..=LONGEST).contains(&len)) {
        return Err(EINVAL);
    }
    let family = family(a)?;
    if c_int::from(family) == own || family == NO_FAMILY { Ok(()) } else { Err(EAFNOSUPPORT) }
}

fn bind(a: &Arguments) -> Result<(), Errno> {
    const FOR_ROOT: core::ops::Range<u16> = 1..1024;
    check_address(a)?;
    match family(a)? {
        INTERNET if FOR_ROOT.contains(&place(a.read(1)?).1) && !identity::can(a.process()?, UseFirstPorts) => {
            Err(EACCES)
        }
        INTERNET => own::bind(a.int(0), place(a.read(1)?)).map_err(|refusal| match refusal {
            NoPlace::Taken => EADDRINUSE,
            NoPlace::NotHere => EADDRNOTAVAIL,
            NoPlace::NotPossible => EINVAL,
        }),
        LOCAL => local_sockets::bind(a),
        NETLINK if is_netlink(a.int(0)) => Ok(()),
        _ => Err(EAFNOSUPPORT),
    }
}

/// To Linux, what is sent to no address at all is for this computer.
fn destination((address, port): Place) -> Place {
    (if address == Address::NONE { Address::THIS_COMPUTER } else { address }, port)
}

fn connect(a: &Arguments) -> Result<(), Errno> {
    check_address(a)?;
    match family(a)? {
        INTERNET => own::connect(a.int(0), destination(place(a.read(1)?))).map_err(|error| {
            if !matches!(error, EINPROGRESS | EALREADY) {
                _ = own::option_value(a.int(0), SOL_SOCKET as c_int, SO_ERROR as c_int);
            }
            Errno(error as u16)
        }),
        LOCAL => local_sockets::connect(a),
        NO_FAMILY if matches!(state(a.int(0))?, State::Datagrams { .. }) => own::forget_peer(a.int(0)).ok_or(ENOBUFS),
        NETLINK if is_netlink(a.int(0)) => Ok(()),
        _ => Err(EAFNOSUPPORT),
    }
}

fn state(number: c_int) -> Result<State, Errno> {
    match sort(number) {
        Some(Sort::Socket(state)) => Ok(state),
        Some(_) if is_only_a_place(number) => Err(EBADF),
        Some(_) => Err(ENOTSOCK),
        None => Err(EBADF),
    }
}

fn listen(a: &Arguments) -> Result<(), Errno> {
    let number = a.int(0);
    match state(number)? {
        State::Server { .. } | State::LocalServer { .. } => Ok(()),
        State::Stream { .. } if own::peer_of(number).is_none() => own::listen(number).ok_or(EADDRINUSE),
        State::Local { end: None } if own::own_name(number).is_some() => own::listen_local(number).ok_or(EADDRINUSE),
        State::Mailbox { kind: mailbox::Kind::Packets, .. } => own::listen_local(number).ok_or(EINVAL),
        State::Datagrams { .. } | State::Netlink { .. } | State::Mailbox { .. } => Err(EOPNOTSUPP),
        State::Stream { .. } | State::Accepted { .. } | State::Local { .. } => Err(EINVAL),
    }
}

fn can_accept(number: c_int) -> Result<(), Errno> {
    match state(number)? {
        State::Server { .. } | State::LocalServer { .. } => Ok(()),
        State::Mailbox { number, kind: mailbox::Kind::Packets } if mailbox::is_listening(number) => Ok(()),
        State::Datagrams { .. } | State::Netlink { .. } | State::Mailbox { kind: mailbox::Kind::Datagrams, .. } => {
            Err(EOPNOTSUPP)
        }
        _ => Err(EINVAL),
    }
}

fn accept(a: &Arguments, flags: u64) -> Result<c_int, Errno> {
    let is_server = matches!(sort(a.int(0)), Some(Sort::Socket(State::Server { .. })));
    let is_mailbox = own::mailbox(a.int(0)).is_some();
    let take = match () {
        () if is_server => own::accept,
        () if is_mailbox => own::accept_mailbox,
        () => own::accept_local,
    };
    let number = loop {
        const LOOK_AGAIN_MS: u64 = 5;
        can_accept(a.int(0))?;
        match take(a.int(0)) {
            Err(Refusal::TryAgain) if waits(a.int(0)) => {}
            answer => break answer?,
        }
        if is_interrupted() {
            return Err(EINTR);
        }
        if !is_server {
            with_interrupts(|| task::sleep_ms(LOOK_AGAIN_MS));
        }
    };
    set_flags(number, flags & (DO_NOT_WAIT | CLOSE_AT_EXEC));
    // A program that passes null does not want the address.
    if is_server {
        _ = a.write_if_wanted(1, internet_address(peer_of_accepted(number).unwrap_or((Address::THIS_COMPUTER, 0))));
        _ = a.write_if_wanted(2, INTERNET_SIZE as c_int);
    } else {
        _ = write_name_if_wanted(a, 1, None);
    }
    Ok(number)
}

fn new_pair(a: &Arguments) -> Result<(), Errno> {
    if a.int(0) != LOCAL.into() {
        return Err(EAFNOSUPPORT);
    }
    a.can_write::<[c_int; 2]>(3)?;
    const KIND: c_int = 0xF;
    let ends = match a.int(1) & KIND {
        1 => own::local_pair(),
        2 | 5 => own::pair_of_mailboxes(a.int(1)),
        _ => return Err(ESOCKTNOSUPPORT),
    };
    let ends = ends.ok_or(EMFILE)?;
    for end in ends {
        set_flags(end, a.word(1));
    }
    a.write(3, ends)
}

fn write_address(a: &Arguments, address: Place) -> Result<(), Errno> {
    a.write(1, internet_address(address))?;
    a.write_if_wanted(2, INTERNET_SIZE as c_int)
}

fn peer_of_accepted(number: c_int) -> Option<Place> {
    if let Some(Sort::Socket(State::Accepted { stream, .. })) = sort(number) { stream.peer() } else { None }
}

fn own_address(a: &Arguments) -> Result<(), Errno> {
    match state(a.int(0))? {
        State::Datagrams { .. } | State::Stream { .. } | State::Server { .. } | State::Accepted { .. } => {
            write_address(a, own::own_place(a.int(0)).ok_or(EBADF)?)
        }
        State::Netlink { number } => {
            a.write(1, netlink_address(number))?;
            a.write_if_wanted(2, NETLINK_SIZE as c_int)
        }
        State::Local { .. } | State::LocalServer { .. } | State::Mailbox { .. } => {
            write_name_if_wanted(a, 1, own::own_name(a.int(0)).as_ref())
        }
    }
}

fn address_of_peer(a: &Arguments) -> Result<(), Errno> {
    state(a.int(0))?;
    match sort(a.int(0)) {
        Some(Sort::Socket(State::Datagrams { .. } | State::Stream { .. })) => {
            write_address(a, own::peer_of(a.int(0)).ok_or(ENOTCONN)?)
        }
        Some(Sort::Socket(State::Accepted { .. })) => write_address(a, peer_of_accepted(a.int(0)).ok_or(ENOTCONN)?),
        Some(Sort::Socket(State::Local { .. } | State::LocalServer { .. } | State::Mailbox { .. })) => {
            own::has_local_peer(a.int(0)).then_some(()).ok_or(ENOTCONN)?;
            write_name_if_wanted(a, 1, own::name_of_peer(a.int(0)).as_ref())
        }
        _ => Err(ENOTCONN),
    }
}

fn set_option(a: &Arguments) -> Result<(), Errno> {
    state(a.int(0))?;
    let len = a.small_len(4).unwrap_or(0);
    let value = a.input(3, if a.has(3) { len } else { 0 })?;
    Errno::from_linux(own::set_option(a.int(0), a.int(1), a.int(2), &value)).map(|_| ())
}

fn option(a: &Arguments) -> Result<(), Errno> {
    state(a.int(0))?;
    let room = usize::try_from(a.read::<c_int>(4)?).map_err(|_| EINVAL)?;
    a.has(3).then_some(()).ok_or(EFAULT)?;
    let mut out = a.output(3, room)?;
    let len = Errno::from_linux(own::get_option(a.int(0), a.int(1), a.int(2), &mut out))?;
    out.give(len as usize).ok_or(EFAULT)?;
    a.write(4, len)
}

fn send_message(a: &Arguments, len: usize) -> Result<usize, Errno> {
    let process = a.process()?;
    if len > mailbox::ROOM {
        return Err(EMSGSIZE);
    }
    let message = Message::with(&a.input(1, len)?).ok_or(ENOMEM)?;
    let to = if a.has(4) { Some(read_name(process, a.word(4), a.len(5))?) } else { None };
    to.as_ref().map_or(Ok(()), |to| to.check_reachable(process))?;
    Ok(transfer::send_message(a.int(0), to.as_ref().map(|to| &to.bytes[..]), message, !a.flag(3, JUST_TRIES))?)
}

fn receive_message(a: &Arguments, room: usize) -> Result<usize, Errno> {
    let message = transfer::receive_message(a.int(0), a.flag(3, PEEKS), !a.flag(3, JUST_TRIES))?;
    let len = message.data.len().min(room);
    user::write(a.word(1), &message.data[..len]).then_some(()).ok_or(EFAULT)?;
    write_name_if_wanted(a, 4, message.from.as_ref())?;
    Ok(if a.flag(3, WHOLE_LENGTH) { message.data.len() } else { len })
}

fn send(a: &Arguments) -> Result<usize, Errno> {
    let len = length(a, 2)?;
    let is_connection = matches!(state(a.int(0))?, State::Stream { .. } | State::Accepted { .. });
    if own::mailbox(a.int(0)).is_some() {
        return send_message(a, len);
    }
    if is_connection || !a.has(4) {
        return user::take_in_parts(a.word(1), len, |data, _| write_some(a.int(0), data, !a.flag(3, JUST_TRIES)));
    }
    if is_netlink(a.int(0)) {
        return write_some(a.int(0), &a.input(1, len)?, true);
    }
    let data = a.input(1, len)?;
    let address = a.read::<[u8; 8]>(4)?;
    if address[..2] != INTERNET.to_le_bytes() {
        return Err(EAFNOSUPPORT);
    }
    send_to(a.int(0), place(address), &data)
}

pub fn send_to(number: c_int, to: Place, data: &[u8]) -> Result<usize, Errno> {
    if data.len() > transfer::LARGEST_DATAGRAM {
        return Err(EMSGSIZE);
    }
    let from = own::inbox_to_send_from(number).ok_or(ENETUNREACH)?;
    transfer::send_to(from, destination(to), data).map_err(|_| ENETUNREACH)
}

fn receive(a: &Arguments) -> Result<usize, Errno> {
    let (room, waits) = (length(a, 2)?, !a.flag(3, JUST_TRIES));
    state(a.int(0))?;
    if own::mailbox(a.int(0)).is_some() {
        return receive_message(a, room);
    }
    if is_netlink(a.int(0)) {
        let answer = next_answer(a.int(0), a.word(3), waits)?;
        let len = answer.len().min(room);
        user::write(a.word(1), &answer[..len]).then_some(()).ok_or(EFAULT)?;
        if a.has(4) {
            a.write(4, netlink_address(0))?;
            a.write_if_wanted(5, NETLINK_SIZE as c_int)?;
        }
        return Ok(if a.flag(3, WHOLE_LENGTH) { answer.len() } else { len });
    }
    if a.flag(3, ASKS_FOR_ERRORS) && own::family(a.int(0)) == Some(INTERNET.into()) {
        return Err(EAGAIN);
    }
    if !matches!(sort(a.int(0)), Some(Sort::Socket(State::Datagrams { .. }))) {
        return receive_from_stream(a, room, waits);
    }
    let datagram = transfer::receive_datagram(a.int(0), waits, a.flag(3, PEEKS))?;
    let len = datagram.data.len().min(room);
    user::write(a.word(1), &datagram.data[..len]).then_some(()).ok_or(EFAULT)?;
    if a.has(4) && a.read::<c_int>(5).unwrap_or(0) >= INTERNET_SIZE as c_int {
        a.write(4, internet_address((datagram.from, datagram.from_port)))?;
        a.write(5, INTERNET_SIZE as c_int)?;
    }
    Ok(if a.flag(3, WHOLE_LENGTH) { datagram.data.len() } else { len })
}

fn receive_from_stream(a: &Arguments, room: usize, waits: bool) -> Result<usize, Errno> {
    const WAITS_FOR_ALL: u64 = 0x100;
    const MOST_SHOWN: usize = 64 * 1024;
    if a.flag(3, PEEKS) {
        let mut out = a.output(1, room.min(MOST_SHOWN))?;
        let len = transfer::look(a.int(0), &mut out, waits)?;
        out.give(len).ok_or(EFAULT)?;
        return Ok(len);
    }
    let mut total = 0;
    loop {
        let read = user::fill_in_parts(a.word(1) + total as u64, room - total, |out, done| {
            Ok(transfer::read_part(a.int(0), out, waits && done == 0)?)
        });
        match read {
            Ok(len) => {
                total += len;
                if len == 0 || total == room || !waits || !a.flag(3, WAITS_FOR_ALL) {
                    return Ok(total);
                }
            }
            Err(error) => return if total > 0 { Ok(total) } else { Err(error) },
        }
    }
}

pub fn next_answer(number: c_int, flags: u64, waits: bool) -> Result<Vec<u8>, Errno> {
    const LOOK_AGAIN_MS: u64 = 50;
    loop {
        if let Some(answer) = own::next_answer(number, flags & PEEKS != 0) {
            return Ok(answer);
        }
        if !waits || !crate::descriptors::programs::waits(number) {
            return Err(EAGAIN);
        }
        if is_interrupted() {
            return Err(EINTR);
        }
        with_interrupts(|| task::sleep_ms(LOOK_AGAIN_MS));
    }
}

fn shut_down(a: &Arguments) -> Result<(), Errno> {
    let state = state(a.int(0))?;
    let ends = match a.int(1) {
        0 => Ends::Read,
        1 => Ends::Write,
        2 => Ends::Both,
        _ => return Err(EINVAL),
    };
    match state {
        // Linux does not mind that nobody is at the other end of these.
        State::Mailbox { .. } => _ = own::stop_mailbox(a.int(0), ends),
        State::Local { .. } => _ = own::stop_local(a.int(0), a.int(1)),
        _ => own::shut_down(a.int(0), ends).ok_or(ENOTCONN)?,
    }
    Ok(())
}

calls! {
    socket 41 |a| => open(a)?;
    connect 42 waits |a| => connect(a)?;
    accept 43 waits |a| => accept(a, 0)?;
    sendto 44 waits |a| => send(a)?;
    recvfrom 45 |a| => receive(a)?;
    shutdown 48 |a| => shut_down(a)?;
    bind 49 |a| => bind(a)?;
    listen 50 |a| => listen(a)?;
    getsockname 51 |a| => own_address(a)?;
    getpeername 52 |a| => address_of_peer(a)?;
    socketpair 53 |a| => new_pair(a)?;
    setsockopt 54 |a| => set_option(a)?;
    getsockopt 55 |a| => option(a)?;
    accept4 288 waits |a| => accept(a, a.word(3))?;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_have_the_port_the_other_way_round() {
        let to = (Address([10, 0, 2, 3]), 53);
        let bytes = internet_address(to);
        assert_eq!(bytes[..8], [2, 0, 0, 53, 10, 0, 2, 3]);
        assert_eq!(place(*bytes.first_chunk().unwrap()), to);
    }
}
