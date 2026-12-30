use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::fmt::{self, Write};
use core::sync::atomic::AtomicU32;

use net::tcp::Close;
use net::{Address, netlink};

use super::Open;
use super::epoll;
use super::kinds::{Caller, FAILED, File, HAS_FAILED, HUNG_UP, Kind, NoCount, Outcome, Refusal, Step, TO_WRITE};
use super::options::{ONLY_6, Options, TAKES_ANY_ADDRESS};
use super::polling::Again;
use super::transfer::Slow;
use crate::ipc::mailbox::{Message, Name, Received, Sent};
use crate::ipc::{mailbox, socket};
use crate::lock::Lock;
use crate::net as network;
use crate::net::datagrams::{Inbox, Line};
use crate::net::stream::{self, Ends, Stream};
use crate::net::{Place, datagrams, overlap, own_address, own_address_towards, server, sockets};
use crate::processes::Process;
use crate::signals::{self, BROKEN_PIPE};
use crate::wait::Wait;
use abi::{ECONNREFUSED, ECONNRESET};

const PORTS_TO_SEND_FROM: core::ops::RangeInclusive<u16> = 49_152..=65_472;
const PORTS_TO_LISTEN_ON: core::ops::RangeInclusive<u16> = 45_000..=60_000;

const LOOK_AGAIN_MS: u64 = 50;

#[derive(Clone, Copy)]
pub enum State {
    Datagrams { place: Place, peer: Option<Place>, is_echo: bool },
    Stream { socket: c_int, place: Place },
    Server { place: Place },
    Accepted { stream: Stream, place: Place },
    Local { end: Option<c_int> },
    LocalServer { listener: usize },
    Mailbox { number: u32, kind: mailbox::Kind },
    Netlink { number: u32 },
}

pub struct Socket {
    pub is_of_6: bool,
    state: Lock<State>,
    own_name: Lock<Option<Name>>,
    peer_name: Lock<Option<Name>>,
    pub options: Lock<Options>,
    pub permissions: AtomicU32,
    answers: Lock<VecDeque<Vec<u8>>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum NoPlace {
    Taken,
    NotHere,
    NotPossible,
}

struct NextPorts {
    to_send_from: u16,
    to_listen_on: u16,
}

/// Locked from the choice of a port until its socket has it, so that no two sockets get the same.
static NEXT_PORTS: Lock<NextPorts> =
    Lock::new(NextPorts { to_send_from: *PORTS_TO_SEND_FROM.start(), to_listen_on: *PORTS_TO_LISTEN_ON.start() });

fn is_there(is_it: impl Fn(&Socket) -> bool) -> bool {
    let has_it = |open: &Arc<Open>| matches!(&open.kind, Kind::Socket(socket) if is_it(socket));
    Process::all().any(|process| super::count(process, has_it) > 0)
}

/// The name of a socket with a connection is that of the server that accepted it.
fn is_name_used(name: &Name) -> bool {
    is_there(|socket| {
        matches!(socket.state(), State::Local { end: None } | State::LocalServer { .. })
            && socket.own_name.lock().as_ref() == Some(name)
    })
}

fn choose_port(
    next: &mut u16,
    range: core::ops::RangeInclusive<u16>,
    is_used: impl Fn(u16) -> bool,
) -> Result<u16, NoPlace> {
    for _ in range.clone() {
        let port = *next;
        *next = if port == *range.end() { *range.start() } else { port + 1 };
        if !is_used(port) {
            return Ok(port);
        }
    }
    Err(NoPlace::Taken)
}

impl Socket {
    pub fn new(state: State) -> Self {
        Self::of(state, false)
    }

    pub fn of(state: State, is_of_6: bool) -> Self {
        Self {
            is_of_6,
            state: Lock::new(state),
            own_name: Lock::new(None),
            peer_name: Lock::new(None),
            options: Lock::new(Options::default()),
            permissions: AtomicU32::new(0o777),
            answers: Lock::new(VecDeque::new()),
        }
    }

    pub fn state(&self) -> State {
        *self.state.lock()
    }

    pub fn kind_number(&self) -> c_int {
        match self.state() {
            State::Datagrams { .. } => 9,
            State::Stream { .. } => 10,
            State::Local { .. } => 12,
            State::LocalServer { .. } => 13,
            State::Server { .. } => 15,
            State::Accepted { .. } => 16,
            State::Netlink { .. } => 21,
            State::Mailbox { .. } => 22,
        }
    }

    pub fn take_error(&self) -> c_int {
        match self.state() {
            State::Stream { socket, .. } => sockets::take_error(socket),
            State::Accepted { stream, .. } => stream.take_failure().map_or(0, sockets::number) as c_int,
            State::Local { end: Some(end) } if socket::take_reset(end) => ECONNRESET as c_int,
            State::Datagrams { .. } if self.inbox().is_some_and(datagrams::take_refusal) => ECONNREFUSED as c_int,
            _ => 0,
        }
    }

    pub fn is_listening(&self) -> bool {
        matches!(self.state(), State::Server { .. } | State::LocalServer { .. })
    }

    pub fn server_place(&self) -> Option<Place> {
        match self.state() {
            State::Server { place } => Some(place),
            _ => None,
        }
    }

    pub fn is_netlink(&self) -> bool {
        matches!(self.state(), State::Netlink { .. })
    }

    pub fn is_for_datagrams(&self) -> bool {
        matches!(self.state(), State::Datagrams { .. })
    }

    pub fn type_number(&self) -> c_int {
        const RAW: c_int = 3;
        match self.state() {
            State::Datagrams { .. } | State::Mailbox { kind: mailbox::Kind::Datagrams, .. } => 2,
            State::Mailbox { kind: mailbox::Kind::Packets, .. } => 5,
            State::Netlink { .. } => RAW,
            _ => 1,
        }
    }

    pub fn family_number(&self) -> c_int {
        match self.state() {
            State::Local { .. } | State::LocalServer { .. } | State::Mailbox { .. } => 1,
            State::Netlink { .. } => netlink::FAMILY.into(),
            _ if self.is_of_6 => 10,
            _ => 2,
        }
    }

    pub fn protocol_number(&self) -> c_int {
        const TCP: c_int = 6;
        const UDP: c_int = 17;
        const ECHO: c_int = 1;
        match self.state() {
            State::Datagrams { is_echo, .. } => {
                if is_echo {
                    ECHO
                } else {
                    UDP
                }
            }
            State::Stream { .. } | State::Server { .. } | State::Accepted { .. } => TCP,
            State::Local { .. } | State::LocalServer { .. } | State::Mailbox { .. } | State::Netlink { .. } => 0,
        }
    }

    pub fn room(&self) -> usize {
        const DATAGRAM_ROOM: usize = 212_992;
        match self.state() {
            State::Datagrams { .. } => DATAGRAM_ROOM,
            State::Stream { .. } | State::Server { .. } | State::Accepted { .. } => sockets::ROOM_TO_RECEIVE,
            State::Local { .. } | State::LocalServer { .. } => socket::ROOM,
            State::Mailbox { .. } => mailbox::ROOM,
            State::Netlink { .. } => netlink::LARGEST_ANSWER,
        }
    }

    pub fn local_end(&self) -> Option<c_int> {
        match self.state() {
            State::Local { end } => end,
            _ => None,
        }
    }

    pub fn mailbox(&self) -> Option<u32> {
        match self.state() {
            State::Mailbox { number, .. } => Some(number),
            _ => None,
        }
    }

    pub fn stream(&self) -> Option<c_int> {
        match self.state() {
            State::Stream { socket, .. } => Some(socket),
            _ => None,
        }
    }

    fn ask_kernel(&self, number: u32, data: &[u8]) -> Outcome {
        const MOST_ANSWERS: usize = 64;
        const LARGEST: usize = 64 * 1024;
        if data.len() > LARGEST {
            return Err(Refusal::IsFull);
        }
        let room = MOST_ANSWERS.saturating_sub(self.answers.lock().len());
        if room == 0 {
            return Err(Refusal::TryAgain);
        }
        let links = crate::net::links();
        let facts = netlink::Facts { links: &links, gateway: crate::net::gateway() };
        self.answers.lock().extend(netlink::answers(data, &facts, number).take(room));
        Ok(data.len())
    }

    pub fn next_answer(&self, stays: bool) -> Option<Vec<u8>> {
        let mut answers = self.answers.lock();
        if stays { answers.front().cloned() } else { answers.pop_front() }
    }

    pub fn program_of_peer(&self) -> Option<c_int> {
        match self.mailbox() {
            Some(number) => mailbox::program_of_peer(number),
            None => socket::program_of_peer(self.local_end()?),
        }
    }

    pub fn bind_local(&self, name: &Name) -> Result<(), Refusal> {
        if let Some(number) = self.mailbox() {
            return mailbox::bind(number, name);
        }
        self.is_unconnected_local().then_some(()).ok_or(Refusal::Failed)?;
        if name.starts_with(&[0]) && is_name_used(name) {
            return Err(Refusal::IsTaken);
        }
        *self.own_name.lock() = Some(name.clone());
        if let Some(end) = self.local_end() {
            socket::set_name(end, name.clone());
        }
        Ok(())
    }

    pub fn own_name(&self) -> Option<Name> {
        self.mailbox().map_or_else(|| self.own_name.lock().clone(), mailbox::name)
    }

    pub fn has_local_peer(&self) -> bool {
        self.mailbox().map_or_else(|| self.local_end().is_some(), mailbox::has_peer)
    }

    pub fn name_of_peer(&self) -> Option<Name> {
        if let Some(number) = self.mailbox() {
            return mailbox::name_of_peer(number);
        }
        let name = self.peer_name.lock().clone();
        name.or_else(|| socket::name_of_peer(self.local_end()?))
    }

    pub fn shut_down(&self, ends: Ends) -> Option<()> {
        match self.state() {
            State::Stream { socket, .. } => sockets::shut_down(socket, ends),
            State::Accepted { stream, .. } => {
                stream.shut_down(ends);
                Some(())
            }
            State::Server { place } if ends != Ends::Write => {
                self.replace(State::Stream { socket: sockets::open()?, place });
                Some(())
            }
            State::Datagrams { peer: None, .. } | State::Netlink { .. } => None,
            _ => Some(()),
        }
    }

    fn is_unconnected_local(&self) -> bool {
        matches!(self.state(), State::Local { .. })
    }

    pub fn listen_local(&self) -> Option<()> {
        if let Some(number) = self.mailbox() {
            return mailbox::listen(number);
        }
        if matches!(self.state(), State::LocalServer { .. }) {
            return Some(());
        }
        let name = self.own_name.lock().clone().filter(|_| self.is_unconnected_local())?;
        self.replace(State::LocalServer { listener: socket::listen(&name)? });
        Some(())
    }

    pub fn accept_local(&self) -> Option<Self> {
        let State::LocalServer { listener } = self.state() else { return None };
        let accepted = Self::new(State::Local { end: Some(socket::accept_pending(listener)?) });
        *accepted.own_name.lock() = self.own_name.lock().clone();
        Some(accepted)
    }

    pub fn connect_local(&self, name: &Name) -> Result<(), Refusal> {
        let nobody = |is_other| if is_other { Refusal::OtherKind } else { Refusal::NobodyThere };
        if let Some(number) = self.mailbox() {
            return mailbox::connect(number, name).map_err(|refusal| match refusal {
                Refusal::NobodyThere => nobody(socket::is_listened_on(name)),
                refusal => refusal,
            });
        }
        self.is_unconnected_local().then_some(()).ok_or(Refusal::Failed)?;
        let end = socket::connect(name, self.own_name()).ok_or_else(|| nobody(mailbox::has_name(name)))?;
        self.replace(State::Local { end: Some(end) });
        *self.peer_name.lock() = Some(name.clone());
        Ok(())
    }

    fn replace(&self, state: State) {
        let before = core::mem::replace(&mut *self.state.lock(), state);
        before.close(Close::AfterSending);
    }

    fn set_place(&self, new: Place) {
        match &mut *self.state.lock() {
            State::Datagrams { place, .. } | State::Stream { place, .. } => *place = new,
            _ => {}
        }
    }

    /// The network can let other tasks run, so `NEXT_PORTS` must be free again by now.
    fn take_port(&self) -> Option<()> {
        match self.state() {
            State::Datagrams { place, is_echo: false, .. } => datagrams::take_port(place),
            _ => Some(()),
        }
    }

    pub fn use_port(&self, port: u16) -> Option<()> {
        self.is_for_datagrams().then(|| self.set_place((Address::NONE, port)))?;
        self.take_port()
    }

    /// Streams and datagrams have ports of their own, so one of each can have the same number.
    fn is_at(&self, wanted: Place, like: State) -> bool {
        match (self.state(), like) {
            (State::Datagrams { place, is_echo, .. }, State::Datagrams { is_echo: other, .. }) => {
                is_echo == other && overlap(place, wanted)
            }
            (State::Stream { place, .. } | State::Server { place }, State::Stream { .. }) => overlap(place, wanted),
            _ => false,
        }
    }

    fn is_in_the_way(&self, wanted: Place, of: &Self) -> bool {
        let is_shared = !self.is_listening() && self.shares_ports() && of.shares_ports();
        !is_shared && self.is_at(wanted, of.state())
    }

    pub fn bind(&self, (at, port): Place) -> Result<(), NoPlace> {
        let is_here = at.is_any() || at.is_loopback() || at.is_group() || at == own_address();
        if !is_here && !self.is_flag_set(TAKES_ANY_ADDRESS.0, TAKES_ANY_ADDRESS.1) {
            return Err(NoPlace::NotHere);
        }
        let is_only_6 = at == Address::ANY_OF_BOTH && self.is_flag_set(ONLY_6.0, ONLY_6.1);
        let at = if is_only_6 { Address::ANY_OF_6 } else { at };
        let (mut next, state) = (NEXT_PORTS.lock(), self.state());
        match state {
            State::Datagrams { place: (_, 0), .. } => {}
            State::Stream { place: (_, 0), socket } if !sockets::has_stream(socket) => {}
            _ => return Err(NoPlace::NotPossible),
        }
        let is_used = |port| is_there(|socket| socket.is_at((at, port), state));
        let port = match port {
            0 => choose_port(&mut next.to_listen_on, PORTS_TO_LISTEN_ON, is_used)?,
            _ if is_there(|socket| socket.is_in_the_way((at, port), self)) => return Err(NoPlace::Taken),
            _ => port,
        };
        self.set_place((at, port));
        drop(next);
        self.take_port().ok_or(NoPlace::Taken)
    }

    fn has_port_to_send_from(&self) -> bool {
        match self.state() {
            State::Datagrams { place: (_, 0), .. } => {
                let (mut next, state) = (NEXT_PORTS.lock(), self.state());
                let State::Datagrams { place: (at, 0), .. } = state else { return true };
                let is_used = |port| is_there(|socket| socket.is_at((at, port), state));
                let port = choose_port(&mut next.to_send_from, PORTS_TO_SEND_FROM, is_used);
                if let Ok(port) = port {
                    self.set_place((at, port));
                }
                drop(next);
                port.is_ok() && self.take_port().is_some()
            }
            State::Datagrams { .. } => true,
            _ => false,
        }
    }

    pub fn inbox(&self) -> Option<Inbox> {
        match self.state() {
            State::Datagrams { place: (at, port @ 1..), peer, is_echo } => {
                let line = if is_echo { Line::Echo(port) } else { Line::Port(port) };
                Some(Inbox { line, at, peer })
            }
            _ => None,
        }
    }

    pub fn inbox_to_send_from(&self) -> Option<Inbox> {
        self.has_port_to_send_from().then(|| self.inbox())?
    }

    pub fn listen(&self) -> Option<()> {
        if matches!(self.state(), State::Server { .. }) {
            return Some(());
        }
        self.stream()?;
        _ = self.bind(self.own_place()?);
        let State::Stream { place: place @ (_, 1..), .. } = self.state() else { return None };
        stream::listen(place, self.wishes())?;
        self.replace(State::Server { place });
        Some(())
    }

    pub fn set_peer(&self, to: Option<Place>) -> Option<()> {
        if let Some(inbox) = self.inbox().filter(|inbox| inbox.peer.is_some()) {
            datagrams::forget_all_but_from_the_peer(inbox);
        }
        if let State::Datagrams { peer, .. } = &mut *self.state.lock() {
            *peer = to;
        }
        self.has_port_to_send_from().then_some(())
    }

    pub fn peer(&self) -> Option<Place> {
        match self.state() {
            State::Datagrams { peer, .. } => peer,
            State::Stream { socket, .. } => sockets::peer(socket),
            _ => None,
        }
    }

    pub fn own_place(&self) -> Option<Place> {
        match self.state() {
            State::Datagrams { place: (at, port), peer: Some((peer, _)), .. } if at.is_any() => {
                Some((own_address_towards(peer), port))
            }
            State::Datagrams { place, .. } | State::Server { place } | State::Accepted { place, .. } => Some(place),
            State::Stream { socket, place } => Some(sockets::own_place(socket).unwrap_or(place)),
            _ => None,
        }
    }
}

impl State {
    fn close(self, how: Close) {
        match self {
            Self::Stream { socket, .. } => sockets::close(socket, how),
            Self::Accepted { stream, .. } => stream.close_as(how),
            Self::Local { end: Some(end) } => {
                socket::close(end);
            }
            Self::LocalServer { listener } => {
                socket::stop_listening(listener);
            }
            Self::Server { place } => stream::stop_listening(place),
            Self::Mailbox { number, .. } => mailbox::close(number),
            Self::Datagrams { place: place @ (_, 1..), is_echo: false, .. } => datagrams::give_port_back(place),
            Self::Datagrams { .. } | Self::Local { end: None } | Self::Netlink { .. } => {}
        }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        let how = self.options.lock().way_to_close();
        self.state().close(how);
    }
}

pub fn signal_local_change(number: c_int) {
    epoll::signal_change(|kind| matches!(kind, Kind::Socket(other) if other.local_end() == Some(number)));
}

fn send_to_local(end: c_int, data: &[u8], wait: Wait) -> Step {
    let mut moved = 0;
    loop {
        match socket::send(end, &data[moved..], wait) {
            Step::Done(Ok(len)) if len > 0 && moved + len < data.len() && wait == Wait::Join => moved += len,
            Step::Done(Ok(len)) => return Step::Done(Ok(moved + len)),
            Step::Done(Err(_)) if moved > 0 => return Step::Done(Ok(moved)),
            Step::Blocked { .. } => return Step::Blocked { moved },
            step => return step,
        }
    }
}

pub fn receive_message(number: u32, stays: bool, wait: Wait, out: &mut Option<Message>) -> Step {
    match mailbox::receive(number, stays, wait) {
        Received::Message(message) => {
            let len = message.data.len();
            *out = Some(message);
            Step::Done(Ok(len))
        }
        Received::End => Step::Done(Ok(0)),
        Received::Nothing => Step::Blocked { moved: 0 },
        Received::NotConnected => Step::Done(Err(Refusal::NotConnected)),
    }
}

pub fn send_message(number: u32, to: Option<&[u8]>, message: &mut Option<Message>, by: Caller) -> Step {
    let len = message.as_ref().map_or(0, |message| message.data.len());
    match mailbox::send(number, to, message, by.wait) {
        Sent::To(receiver) => {
            epoll::signal_change(|kind| matches!(kind, Kind::Socket(other) if other.mailbox() == Some(receiver)));
            Step::Done(Ok(len))
        }
        Sent::Blocked => Step::Blocked { moved: 0 },
        Sent::Refused(refusal) => {
            if refusal == Refusal::PeerIsGone {
                signals::send(by.process, BROKEN_PIPE);
            }
            Step::Done(Err(refusal))
        }
    }
}

impl Socket {
    pub fn look(&self, by: Caller, out: &mut [u8]) -> Step {
        match self.state() {
            State::Local { end: Some(end) } => socket::look(end, out, by.wait),
            _ => self.read(by, out),
        }
    }
}

impl File for Socket {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        match self.state() {
            State::Datagrams { .. } => match self.inbox() {
                Some(inbox) => Step::Slow(Slow::Datagrams { inbox, to: None }),
                None => Step::LookAgain { after_ms: LOOK_AGAIN_MS },
            },
            State::Stream { socket, .. } if !sockets::has_stream(socket) => Step::Done(Err(Refusal::NotConnected)),
            State::Stream { socket, .. } => Step::Slow(Slow::Stream(socket)),
            State::Server { .. } => Step::Done(Err(Refusal::NotConnected)),
            State::Accepted { stream, .. } => Step::Slow(Slow::Accepted(stream)),
            State::Local { end: None } | State::LocalServer { .. } => Step::Done(Err(Refusal::NotPossible)),
            State::Local { end: Some(end) } => socket::receive(end, out, by.wait),
            State::Netlink { .. } => match self.next_answer(false) {
                Some(answer) => {
                    let len = answer.len().min(out.len());
                    out[..len].copy_from_slice(&answer[..len]);
                    Step::Done(Ok(len))
                }
                None => Step::LookAgain { after_ms: LOOK_AGAIN_MS },
            },
            State::Mailbox { number, .. } => {
                let mut message = None;
                match receive_message(number, false, by.wait, &mut message) {
                    Step::Done(Ok(len)) => {
                        let len = len.min(out.len());
                        out[..len].copy_from_slice(&message.unwrap_or_default().data[..len]);
                        Step::Done(Ok(len))
                    }
                    step => step,
                }
            }
        }
    }

    fn write(&self, by: Caller, data: &[u8]) -> Step {
        match self.state() {
            State::Datagrams { peer: None, .. } => Step::Done(Err(Refusal::NoDestination)),
            State::Datagrams { peer, .. } => self.inbox_to_send_from().map_or(FAILED, |inbox| {
                let to = peer.map(|to| (to, self.options.lock().marks_towards(to.0)));
                Step::Slow(Slow::Datagrams { inbox, to })
            }),
            State::Stream { socket, .. } => Step::Slow(Slow::Stream(socket)),
            State::Accepted { stream, .. } => Step::Slow(Slow::Accepted(stream)),
            State::Local { end: Some(end) } => {
                let is_alone = socket::ended(end) & HUNG_UP != 0;
                let step = if is_alone { FAILED } else { send_to_local(end, data, by.wait) };
                if let Step::Done(Err(_)) = step {
                    signals::send(by.process, BROKEN_PIPE);
                    return Step::Done(Err(Refusal::PeerIsGone));
                }
                step
            }
            State::Netlink { number } => Step::Done(self.ask_kernel(number, data)),
            State::Mailbox { number, .. } => match Message::with(data) {
                Some(message) => send_message(number, None, &mut Some(message), by),
                None => Step::Done(Err(Refusal::IsFull)),
            },
            State::Local { end: None } | State::LocalServer { .. } => Step::Done(Err(Refusal::NotConnected)),
            State::Server { .. } => {
                signals::send(by.process, BROKEN_PIPE);
                Step::Done(Err(Refusal::PeerIsGone))
            }
        }
    }

    fn can_read(&self, _: Process) -> bool {
        match self.state() {
            State::Datagrams { .. } => self.inbox().and_then(datagrams::next_len).is_some(),
            State::Stream { socket, .. } => sockets::can_read(socket),
            State::Server { place } => {
                server::announce(place.1);
                stream::has_request(place)
            }
            State::Accepted { stream, .. } => stream.is_readable(),
            State::Local { end } => end.is_some_and(socket::can_read),
            State::LocalServer { listener } => socket::has_pending(listener),
            State::Mailbox { number, .. } => mailbox::can_read(number),
            State::Netlink { .. } => !self.answers.lock().is_empty(),
        }
    }

    fn can_write(&self, _: Process) -> bool {
        match self.state() {
            State::Datagrams { .. } | State::Netlink { .. } => true,
            State::Accepted { stream, .. } => stream.is_writable(),
            State::Stream { socket, .. } => sockets::can_write(socket),
            State::Local { end } => end.is_none_or(socket::can_write),
            State::Mailbox { number, .. } => mailbox::can_write(number),
            State::Server { .. } | State::LocalServer { .. } => false,
        }
    }

    fn hear(&self, wanted: u32, joins: bool) -> Again {
        let writes = wanted & TO_WRITE != 0;
        match self.state() {
            State::Datagrams { .. } | State::Stream { .. } | State::Server { .. } | State::Accepted { .. } => {
                return network::hear(joins);
            }
            State::Local { end: Some(end) } => socket::hear(end, writes, joins),
            State::LocalServer { listener } => socket::hear_of_callers(listener, joins),
            State::Mailbox { number, .. } => mailbox::hear(number, writes, joins),
            State::Netlink { .. } => return Again::Soon,
            State::Local { end: None } => {}
        }
        Again::WhenWoken
    }

    fn times_changed(&self) -> u32 {
        match self.state() {
            State::Local { end: Some(end) } => socket::times_changed(end),
            State::Mailbox { number, .. } => mailbox::times_changed(number),
            State::Datagrams { .. } => datagrams::times_arrived(),
            State::Stream { socket, .. } => sockets::times_arrived(socket),
            State::Accepted { stream, .. } => stream.times_arrived(),
            State::Server { place } => stream::times_asked(place),
            State::LocalServer { listener } => socket::times_asked(listener),
            State::Local { end: None } | State::Netlink { .. } => 0,
        }
    }

    fn ended(&self) -> u32 {
        match self.state() {
            State::Stream { socket, .. } => sockets::ended(socket),
            State::Accepted { stream, .. } => stream.ended(),
            State::Local { end } => end.map_or(HUNG_UP, socket::ended),
            State::Mailbox { number, .. } => mailbox::ended(number),
            State::Datagrams { .. } if self.inbox().is_some_and(datagrams::was_refused) => HAS_FAILED,
            State::Server { .. } | State::LocalServer { .. } | State::Datagrams { .. } | State::Netlink { .. } => 0,
        }
    }

    fn unread(&self, _: Process) -> Result<usize, NoCount> {
        match self.state() {
            State::Datagrams { .. } => Ok(self.inbox().and_then(datagrams::next_len).unwrap_or(0)),
            State::Stream { socket, .. } => sockets::unread(socket).ok_or(NoCount::NotConnected),
            State::Accepted { stream, .. } => Ok(stream.unread()),
            State::Local { end } => Ok(end.and_then(socket::unread).unwrap_or(0)),
            State::Mailbox { number, .. } => Ok(mailbox::next_len(number)),
            State::Netlink { .. } => Ok(self.answers.lock().front().map_or(0, Vec::len)),
            State::Server { .. } | State::LocalServer { .. } => Err(NoCount::NotConnected),
        }
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        match self.state() {
            State::Datagrams { place: (at, port), .. } => write!(out, "datagram socket at {at}:{port}"),
            State::Stream { socket, place: (at, port) } => {
                write!(out, "stream socket {socket} at {at}:{port} unread={:?}", sockets::unread(socket))
            }
            State::Server { place: (at, port) } => write!(out, "listening at {at}:{port}"),
            State::Accepted { stream, place: (at, port) } => {
                write!(out, "accepted at {at}:{port} unread={}", stream.unread())
            }
            State::Local { end: None } => write!(out, "local socket"),
            State::Local { end: Some(end) } => {
                let (unread, room) = (socket::unread(end), socket::room_to_write(end));
                write!(out, "local socket end={end} unread={unread:?} room_to_write={room:?}")
            }
            State::LocalServer { listener } => write!(out, "local listener {listener}"),
            State::Mailbox { number, kind } => write!(out, "mailbox {number} for {kind:?}"),
            State::Netlink { number } => write!(out, "netlink socket {number}"),
        }
    }
}
