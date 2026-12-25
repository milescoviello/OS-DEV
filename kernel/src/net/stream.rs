use net::Address;
use net::tcp::{End, Read};

use super::neighbours::route_to;
use super::{Entry, Network, Wire, copy, wait, with, zeroed};

const CONNECT_MS: u64 = 6000;
const NO_PROGRESS_MS: u64 = 20_000;
const LARGEST_COPY: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Stream(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Unreachable,
    Refused,
    TimedOut,
    NoRoom,
}

impl Network {
    fn entry(&mut self, stream: Stream) -> Option<(&mut Entry, &mut Wire)> {
        let entry = self.connections.iter_mut().find(|entry| entry.id == stream.0)?;
        Some((entry, &mut self.wire))
    }

    fn write(&mut self, stream: Stream, data: &[u8], now: u64) -> Option<usize> {
        let (Entry { route, connection, .. }, wire) = self.entry(stream)?;
        connection.is_open().then(|| connection.write(data, now, &mut |segment| wire.send_segment(route, segment)))
    }

    fn read(&mut self, stream: Stream, out: &mut [u8]) -> Read {
        let Some((Entry { route, connection, .. }, wire)) = self.entry(stream) else { return Read::End };
        connection.read(out, &mut |segment| wire.send_segment(route, segment))
    }
}

pub fn has_request(port: u16) -> bool {
    with(|network, now| network.requests.iter().any(|request| request.is_for(port, now)))
}

impl Stream {
    pub fn of(id: u32) -> Self {
        Self(id)
    }

    pub fn id(self) -> u32 {
        self.0
    }

    pub fn connect(to: Address, port: u16) -> Result<Self, Failure> {
        let route = route_to(to).ok_or(Failure::Unreachable)?;
        let stream = with(|network, now| network.ask_for_connection(route, port, now)).map(Self);
        let stream = stream.ok_or(Failure::NoRoom)?;
        let answer = wait(CONNECT_MS, |network, _| {
            let Some((Entry { connection, .. }, _)) = network.entry(stream) else { return Some(Some(End::Reset)) };
            (!connection.is_asking()).then(|| connection.end())
        });
        let failure = match answer {
            Some(None) => return Ok(stream),
            Some(Some(End::Refused | End::Reset)) => Failure::Refused,
            _ => Failure::TimedOut,
        };
        stream.close();
        Err(failure)
    }

    pub fn accept(port: u16, most_ms: u64) -> Option<Self> {
        wait(most_ms, |network, now| network.answer_request(port, now)).map(Self)
    }

    /// Through memory of its own: a program that unmaps `out` meanwhile would end here with the network locked.
    pub fn read(self, out: &mut [u8], most_ms: u64) -> Read {
        let Some(mut part) = zeroed(out.len().min(LARGEST_COPY)) else { return Read::Nothing };
        let read =
            wait(most_ms, |network, _| Some(network.read(self, &mut part)).filter(|read| *read != Read::Nothing));
        if let Some(Read::Data(len)) = read {
            out[..len].copy_from_slice(&part[..len]);
        }
        read.unwrap_or(Read::Nothing)
    }

    pub fn write(self, data: &[u8]) -> Option<()> {
        for part in data.chunks(LARGEST_COPY) {
            let part = copy(part)?;
            let mut rest = &part[..];
            while !rest.is_empty() {
                let written = wait(NO_PROGRESS_MS, |network, now| match network.write(self, rest, now) {
                    Some(0) => None,
                    written => Some(written),
                });
                rest = &rest[written??..];
            }
        }
        Some(())
    }

    pub fn close(self) {
        with(|network, now| {
            let Some((Entry { route, connection, abandoned_at, .. }, wire)) = network.entry(self) else { return };
            connection.close_after_sending(now, &mut |segment| wire.send_segment(route, segment));
            *abandoned_at = Some(now);
        });
    }

    fn ask<T>(self, or: T, ask: impl FnOnce(&Entry) -> T) -> T {
        with(|network, _| match network.entry(self) {
            Some((entry, _)) => ask(entry),
            None => or,
        })
    }

    pub fn unread(self) -> usize {
        self.ask(0, |entry| entry.connection.unread())
    }

    pub fn is_readable(self) -> bool {
        self.ask(true, |entry| entry.connection.is_readable())
    }

    pub fn is_writable(self) -> bool {
        self.ask(true, |entry| entry.connection.room_to_write() > 0 || !entry.connection.is_open())
    }

    pub fn own_port(self) -> u16 {
        self.ask(0, |entry| entry.own_port)
    }

    pub fn peer(self) -> Option<(Address, u16)> {
        self.ask(None, |entry| entry.connection.is_open().then_some((entry.route.to, entry.port)))
    }
}
