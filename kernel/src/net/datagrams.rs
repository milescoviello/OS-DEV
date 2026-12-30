use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use net::Address;
use net::wire::{Frame, Marks, Packet, Route};

use super::neighbours::route_to;
use super::{Network, Place, copy, is_called_away, push_newest, random_number, wait, wait_unless, with};

const MOST: usize = 256;
const KEPT_MS: u64 = 5000;

/// Where a datagram arrives. The number of an echo is no port, so both can be the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Port(u16),
    Echo(u16),
}

#[derive(Clone, Copy, Debug)]
pub struct Inbox {
    pub line: Line,
    pub at: Address,
    pub peer: Option<Place>,
}

impl From<Line> for Inbox {
    fn from(line: Line) -> Self {
        Self { line, at: Address::NONE, peer: None }
    }
}

impl From<u16> for Inbox {
    fn from(port: u16) -> Self {
        Line::Port(port).into()
    }
}

impl Inbox {
    /// Only a socket with a peer hears of refusals, because the others could not tell whose it is.
    fn refusable(&self) -> Option<(u16, Place)> {
        match self.line {
            Line::Port(port) => self.peer.map(|peer| (port, peer)),
            Line::Echo(_) => None,
        }
    }

    fn takes(&self, datagram: &Datagram) -> bool {
        let is_echo = matches!(self.line, Line::Echo(_));
        let is_from = |(peer, port)| peer == datagram.from && (is_echo || port == datagram.from_port);
        self.line == datagram.line && self.at.takes_in(datagram.to) && self.peer.is_none_or(is_from)
    }
}

#[derive(Clone)]
pub struct Datagram {
    pub from: Address,
    pub from_port: u16,
    pub data: Vec<u8>,
    pub to: Address,
    pub arrived_ns: u64,
    pub marks: Marks,
    line: Line,
    at: u64,
}

static ARRIVED: AtomicU32 = AtomicU32::new(0);

/// Of all sockets, because one that looks again for nothing does no harm.
pub fn times_arrived() -> u32 {
    ARRIVED.load(Relaxed)
}

impl Network {
    pub fn keep_datagram(&mut self, packet: &Packet, from_port: u16, line: Line, data: &[u8], now: u64) {
        self.datagrams.retain(|datagram| now - datagram.at < KEPT_MS);
        if let Some(data) = copy(data) {
            ARRIVED.fetch_add(1, Relaxed);
            let Packet { from, to, marks, .. } = *packet;
            push_newest(
                &mut self.datagrams,
                MOST,
                Datagram { from, from_port, data, to, arrived_ns: crate::timer::ns(), marks, line, at: now },
            );
        }
    }

    pub fn take_datagram(&mut self, inbox: impl Into<Inbox>) -> Option<Datagram> {
        let inbox = inbox.into();
        let place = self.datagrams.iter().position(|datagram| inbox.takes(datagram))?;
        self.datagrams.remove(place)
    }
}

pub fn send(to: Address, to_port: u16, from_port: u16, data: &[u8]) -> Option<()> {
    send_with(Marks::USUAL, (to, to_port), from_port, data)
}

pub fn send_with(marks: Marks, (to, to_port): Place, from_port: u16, data: &[u8]) -> Option<()> {
    let route = Route { marks, ..route_to(to)? };
    with(|network, now| {
        network.ports.use_for_a_while(from_port, now);
        let number = network.wire.next_number();
        match Frame::udp(&route, number, from_port, to_port, data) {
            Some(frame) => network.wire.send(to, &frame),
            None => Frame::udp_in_parts(&route, number, from_port, to_port, data)?
                .for_each(|frame| network.wire.send(to, &frame)),
        }
        Some(())
    })
}

pub fn send_echo(marks: Marks, to: Address, id: u16, question: &[u8]) -> Option<()> {
    let route = Route { marks, ..route_to(to)? };
    let frame = Frame::echo_with(&route, id, question)?;
    with(|network, _| network.wire.send(to, &frame));
    Some(())
}

pub fn receive(inbox: impl Into<Inbox>, most_ms: u64) -> Option<Datagram> {
    let inbox = inbox.into();
    if let Line::Port(port) = inbox.line {
        expect_a_receiver(port);
    }
    match take(inbox, most_ms, false)? {
        Taken::Datagram(datagram) => Some(datagram),
        Taken::Refusal => None,
    }
}

pub fn expect_a_receiver(port: u16) {
    with(|network, now| network.ports.use_for_a_while(port, now));
}

pub enum Taken {
    Datagram(Datagram),
    Refusal,
}

pub fn take(inbox: Inbox, most_ms: u64, stays: bool) -> Option<Taken> {
    wait_unless(is_called_away, most_ms, |network, now| {
        if inbox.refusable().is_some_and(|(port, peer)| network.ports.take_refusal(port, peer, now)) {
            return Some(Taken::Refusal);
        }
        let datagram = if stays {
            network.datagrams.iter().find(|datagram| inbox.takes(datagram)).cloned()
        } else {
            network.take_datagram(inbox)
        };
        datagram.map(Taken::Datagram)
    })
}

pub fn take_port(place: Place) -> Option<()> {
    with(|network, _| network.ports.take(place))
}

pub fn give_port_back(place: Place) {
    with(|network, _| network.ports.give_back(place));
}

pub fn take_refusal(inbox: Inbox) -> bool {
    let Some((port, peer)) = inbox.refusable() else { return false };
    with(|network, now| network.ports.take_refusal(port, peer, now))
}

pub fn was_refused(inbox: Inbox) -> bool {
    inbox.refusable().is_some_and(|(port, peer)| with(|network, now| network.ports.was_refused(port, peer, now)))
}

pub fn forget_all_but_from_the_peer(inbox: Inbox) {
    let from_anyone = Inbox { peer: None, ..inbox };
    with(|network, _| {
        network.datagrams.retain(|datagram| inbox.takes(datagram) || !from_anyone.takes(datagram));
    });
}

pub fn next_len(inbox: impl Into<Inbox>) -> Option<usize> {
    let inbox = inbox.into();
    with(|network, _| network.datagrams.iter().find(|datagram| inbox.takes(datagram)).map(|next| next.data.len()))
}

pub fn unused_port() -> u16 {
    const FIRST: u16 = 49_152;
    FIRST + random_number() as u16 % (u16::MAX - FIRST)
}

pub fn ask<T>(
    to: Address,
    port: u16,
    question: &[u8],
    tries: u32,
    each_ms: u64,
    mut read: impl FnMut(&[u8]) -> Option<T>,
) -> Option<T> {
    let own_port = unused_port();
    for _ in 0..tries {
        send(to, port, own_port, question)?;
        let answer = wait(each_ms, |network, _| {
            let datagram = network.take_datagram(own_port)?;
            read(&datagram.data).filter(|_| datagram.from == to && datagram.from_port == port)
        });
        if answer.is_some() {
            return answer;
        }
    }
    None
}
