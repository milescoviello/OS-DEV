use alloc::vec::Vec;

use net::Address;
use net::wire::Frame;

use super::neighbours::route_to;
use super::{Network, copy, is_called_away, push_newest, random_number, wait, wait_unless, with};

const MOST: usize = 256;
const KEPT_MS: u64 = 5000;

/// Where a datagram arrives. The number of an echo is no port, so both can be the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Port(u16),
    Echo(u16),
}

impl From<u16> for Line {
    fn from(port: u16) -> Self {
        Self::Port(port)
    }
}

#[derive(Clone)]
pub struct Datagram {
    pub from: Address,
    pub from_port: u16,
    pub data: Vec<u8>,
    to: Line,
    at: u64,
}

impl Network {
    pub fn keep_datagram(&mut self, from: Address, from_port: u16, to: Line, data: &[u8], now: u64) {
        self.datagrams.retain(|datagram| now - datagram.at < KEPT_MS);
        if let Some(data) = copy(data) {
            push_newest(&mut self.datagrams, MOST, Datagram { from, from_port, data, to, at: now });
        }
    }

    pub fn take_datagram(&mut self, line: impl Into<Line>) -> Option<Datagram> {
        let line = line.into();
        let place = self.datagrams.iter().position(|datagram| datagram.to == line)?;
        self.datagrams.remove(place)
    }
}

pub fn send(to: Address, to_port: u16, from_port: u16, data: &[u8]) -> Option<()> {
    let route = route_to(to)?;
    with(|network, _| {
        let number = network.wire.next_number();
        match Frame::udp(&route, number, from_port, to_port, data) {
            Some(frame) => network.wire.send(to, &frame),
            None => Frame::udp_in_parts(&route, number, from_port, to_port, data)?
                .for_each(|frame| network.wire.send(to, &frame)),
        }
        Some(())
    })
}

pub fn send_echo(to: Address, id: u16, question: &[u8]) -> Option<()> {
    let route = route_to(to)?;
    let frame = Frame::echo_with(&route, id, question)?;
    with(|network, _| network.wire.send(to, &frame));
    Some(())
}

pub fn receive(line: impl Into<Line>, most_ms: u64) -> Option<Datagram> {
    take(line.into(), most_ms, false)
}

pub fn take(line: Line, most_ms: u64, stays: bool) -> Option<Datagram> {
    wait_unless(is_called_away, most_ms, |network, _| {
        if stays {
            network.datagrams.iter().find(|datagram| datagram.to == line).cloned()
        } else {
            network.take_datagram(line)
        }
    })
}

pub fn next_len(line: Line) -> Option<usize> {
    with(|network, _| network.datagrams.iter().find(|datagram| datagram.to == line).map(|next| next.data.len()))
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
