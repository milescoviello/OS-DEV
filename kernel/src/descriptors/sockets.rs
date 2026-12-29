use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::fmt::{self, Write};

use net::{Address, netlink};

use super::Open;
use super::epoll;
use super::kinds::{Caller, FAILED, File, HUNG_UP, Kind, NoCount, Outcome, Refusal, Step};
use super::options::Options;
use super::transfer::Slow;
use crate::ipc::mailbox::{Message, Name, Received, Sent};
use crate::ipc::{mailbox, socket};
use crate::lock::Lock;
use crate::net::datagrams::Line;
use crate::net::stream::{self, Ends, Stream};
use crate::net::{datagrams, own_address, server, sockets};
use crate::processes::Process;
use crate::signals::{self, BROKEN_PIPE};
use crate::wait::Wait;

const PORTS_TO_SEND_FROM: core::ops::RangeInclusive<u16> = 49_152..=65_472;
const PORTS_TO_LISTEN_ON: core::ops::RangeInclusive<u16> = 45_000..=60_000;

const LOOK_AGAIN_MS: u64 = 50;

pub type Place = (Address, u16);

#[derive(Clone, Copy)]
pub enum State {
    Datagrams { port: u16, peer: Option<Place>, is_echo: bool },
    Stream { socket: c_int, port: u16 },
    Server { port: u16 },
    Accepted { stream: Stream, port: u16 },
    Local { end: Option<c_int> },
    LocalServer { listener: usize },
    Mailbox { number: u32, kind: mailbox::Kind },
    Netlink { number: u32 },
}

pub struct Socket {
    state: Lock<State>,
    own_name: Lock<Option<Name>>,
    peer_name: Lock<Option<Name>>,
    pub options: Lock<Options>,
    answers: Lock<VecDeque<Vec<u8>>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum NoPort {
    Taken,
    Unavailable,
}

struct NextPorts {
    to_send_from: u16,
    to_listen_on: u16,
}

/// Locked from the choice of a port until its socket has it, so that no two sockets get the same.
static NEXT_PORTS: Lock<NextPorts> =
    Lock::new(NextPorts { to_send_from: *PORTS_TO_SEND_FROM.start(), to_listen_on: *PORTS_TO_LISTEN_ON.start() });

fn line(port: u16, is_echo: bool) -> Line {
    if is_echo { Line::Echo(port) } else { Line::Port(port) }
}

/// The name of a socket with a connection is that of the server that accepted it.
fn is_name_used(name: &Name) -> bool {
    let has_name = |open: &Arc<Open>| match &open.kind {
        Kind::Socket(socket) if matches!(socket.state(), State::Local { end: None } | State::LocalServer { .. }) => {
            socket.own_name.lock().as_ref() == Some(name)
        }
        _ => false,
    };
    Process::all().any(|process| super::count(process, has_name) > 0)
}

fn is_port_used(port: u16, is_it: impl Fn(State) -> Option<u16>) -> bool {
    let has_port = |open: &Arc<Open>| matches!(&open.kind, Kind::Socket(socket) if is_it(socket.state()) == Some(port));
    Process::all().any(|process| super::count(process, has_port) > 0)
}

pub fn is_listened_on(port: u16) -> bool {
    is_port_used(port, |state| match state {
        State::Server { port } => Some(port),
        _ => None,
    })
}

fn is_sent_from(port: u16) -> bool {
    is_port_used(port, |state| match state {
        State::Server { port } | State::Datagrams { port, .. } => Some(port),
        _ => None,
    })
}

fn choose_port(
    next: &mut u16,
    range: core::ops::RangeInclusive<u16>,
    is_used: impl Fn(u16) -> bool,
) -> Result<u16, NoPort> {
    for _ in range.clone() {
        let port = *next;
        *next = if port == *range.end() { *range.start() } else { port + 1 };
        if !is_used(port) {
            return Ok(port);
        }
    }
    Err(NoPort::Unavailable)
}

impl Socket {
    pub fn new(state: State) -> Self {
        Self {
            state: Lock::new(state),
            own_name: Lock::new(None),
            peer_name: Lock::new(None),
            options: Lock::new(Options::default()),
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

    pub fn is_listening(&self) -> bool {
        matches!(self.state(), State::Server { .. } | State::LocalServer { .. })
    }

    pub fn server_port(&self) -> Option<u16> {
        match self.state() {
            State::Server { port } => Some(port),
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
        const DATAGRAM_ROOM: usize = 8192;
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

    pub fn port(&self) -> u16 {
        match self.state() {
            State::Datagrams { port, .. }
            | State::Stream { port, .. }
            | State::Server { port }
            | State::Accepted { port, .. } => port,
            State::Local { .. } | State::LocalServer { .. } | State::Mailbox { .. } | State::Netlink { .. } => 0,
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
        Ok(())
    }

    pub fn own_name(&self) -> Option<Name> {
        self.mailbox().map_or_else(|| self.own_name.lock().clone(), mailbox::name)
    }

    pub fn has_local_peer(&self) -> bool {
        self.mailbox().map_or_else(|| self.local_end().is_some(), mailbox::has_peer)
    }

    pub fn name_of_peer(&self) -> Option<Name> {
        self.mailbox().map_or_else(|| self.peer_name.lock().clone(), mailbox::name_of_peer)
    }

    pub fn shut_down(&self, ends: Ends) -> Option<()> {
        match self.state() {
            State::Stream { socket, .. } => sockets::shut_down(socket, ends),
            State::Accepted { stream, .. } => {
                stream.shut_down(ends);
                Some(())
            }
            State::Server { port } if ends != Ends::Write => {
                self.replace(State::Stream { socket: sockets::open()?, port });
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
        if let Some(number) = self.mailbox() {
            return mailbox::connect(number, name);
        }
        self.is_unconnected_local().then_some(()).ok_or(Refusal::Failed)?;
        self.replace(State::Local { end: Some(socket::connect(name).ok_or(Refusal::NobodyThere)?) });
        *self.peer_name.lock() = Some(name.clone());
        Ok(())
    }

    fn replace(&self, state: State) {
        let before = core::mem::replace(&mut *self.state.lock(), state);
        before.close();
    }

    fn set_port(&self, new: u16) {
        match &mut *self.state.lock() {
            State::Datagrams { port, .. } | State::Stream { port, .. } => *port = new,
            _ => {}
        }
    }

    pub fn use_port(&self, port: u16) -> Option<()> {
        self.is_for_datagrams().then(|| self.set_port(port))
    }

    pub fn bind(&self, port: u16) -> Result<u16, NoPort> {
        if !matches!(self.state(), State::Datagrams { .. } | State::Stream { .. }) {
            return Err(NoPort::Unavailable);
        }
        let mut next = NEXT_PORTS.lock();
        if port == 0 {
            self.set_port(choose_port(&mut next.to_listen_on, PORTS_TO_LISTEN_ON, is_listened_on)?);
        } else if is_listened_on(port) {
            return Err(NoPort::Taken);
        } else {
            self.set_port(port);
        }
        Ok(port)
    }

    pub fn port_to_send_from(&self) -> Option<u16> {
        let State::Datagrams { port, .. } = self.state() else { return None };
        if port != 0 {
            return Some(port);
        }
        let mut next = NEXT_PORTS.lock();
        self.set_port(choose_port(&mut next.to_send_from, PORTS_TO_SEND_FROM, is_sent_from).ok()?);
        Some(self.port())
    }

    pub fn line(&self) -> Option<Line> {
        match self.state() {
            State::Datagrams { port, is_echo, .. } => (port != 0).then(|| line(port, is_echo)),
            _ => None,
        }
    }

    pub fn line_to_send_from(&self) -> Option<Line> {
        self.port_to_send_from()?;
        self.line()
    }

    pub fn listen(&self) -> Option<()> {
        if matches!(self.state(), State::Server { .. }) {
            return Some(());
        }
        self.stream()?;
        if self.port() == 0 {
            self.bind(0).ok()?;
        }
        stream::listen(self.port())?;
        self.replace(State::Server { port: self.port() });
        Some(())
    }

    pub fn set_peer(&self, to: Place) -> Option<()> {
        if let State::Datagrams { peer, .. } = &mut *self.state.lock() {
            *peer = Some(to);
        }
        self.port_to_send_from().map(|_| ())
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
            State::Datagrams { port, .. } => Some((own_address(), port)),
            State::Stream { socket, .. } => Some(sockets::own_place(socket).unwrap_or_else(|| (own_address(), 0))),
            _ => None,
        }
    }
}

impl State {
    fn close(self) {
        match self {
            Self::Stream { socket, .. } => sockets::close(socket),
            Self::Accepted { stream, .. } => stream.close(),
            Self::Local { end: Some(end) } => {
                socket::close(end);
            }
            Self::LocalServer { listener } => {
                socket::stop_listening(listener);
            }
            Self::Server { port } => stream::stop_listening(port),
            Self::Mailbox { number, .. } => mailbox::close(number),
            Self::Datagrams { .. } | Self::Local { end: None } | Self::Netlink { .. } => {}
        }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.state().close();
    }
}

pub fn note_local_ready(number: c_int) {
    epoll::note_other_side_ready(|kind| matches!(kind, Kind::Socket(other) if other.local_end() == Some(number)));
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
            epoll::note_other_side_ready(
                |kind| matches!(kind, Kind::Socket(other) if other.mailbox() == Some(receiver)),
            );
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
            State::Datagrams { port: 0, .. } => Step::LookAgain { after_ms: LOOK_AGAIN_MS },
            State::Datagrams { port, is_echo, .. } => {
                Step::Slow(Slow::Datagrams { line: line(port, is_echo), to: None })
            }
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
            State::Datagrams { peer, .. } => {
                let place = peer.and_then(|peer| Some((self.line_to_send_from()?, peer)));
                place.map_or(FAILED, |(line, peer)| Step::Slow(Slow::Datagrams { line, to: Some(peer) }))
            }
            State::Stream { socket, .. } => Step::Slow(Slow::Stream(socket)),
            State::Accepted { stream, .. } => Step::Slow(Slow::Accepted(stream)),
            State::Local { end: Some(end) } => {
                let is_alone = socket::ended(end) & HUNG_UP != 0;
                let step = if is_alone { FAILED } else { socket::send(end, data, by.wait) };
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
            State::Datagrams { port, is_echo, .. } => port != 0 && datagrams::next_len(line(port, is_echo)).is_some(),
            State::Stream { socket, .. } => sockets::can_read(socket),
            State::Server { port } => {
                server::announce(port);
                stream::has_request(port)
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

    fn ended(&self) -> u32 {
        match self.state() {
            State::Stream { socket, .. } => sockets::ended(socket),
            State::Accepted { stream, .. } => stream.ended(),
            State::Local { end } => end.map_or(HUNG_UP, socket::ended),
            State::Mailbox { number, .. } => mailbox::ended(number),
            State::Server { .. } | State::LocalServer { .. } | State::Datagrams { .. } | State::Netlink { .. } => 0,
        }
    }

    fn unread(&self, _: Process) -> Result<usize, NoCount> {
        match self.state() {
            State::Datagrams { port, is_echo, .. } => Ok(datagrams::next_len(line(port, is_echo)).unwrap_or(0)),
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
            State::Datagrams { port, .. } => write!(out, "datagram socket port={port}"),
            State::Stream { socket, port } => {
                write!(out, "stream socket {socket} port={port} unread={:?}", sockets::unread(socket))
            }
            State::Server { port } => write!(out, "listening on port {port}"),
            State::Accepted { stream, port } => write!(out, "accepted on port {port} unread={}", stream.unread()),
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
