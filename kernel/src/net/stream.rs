use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use alloc::vec::Vec;

use net::Address;
use net::tcp::{Close, End, Read, Rooms};

use super::neighbours::route_to;
use super::{
    ABANDONED_MS, Entry, Network, Place, Wire, copy, is_called_away, overlap, server, takes_in, wait, wait_unless,
    with, zeroed,
};
use crate::descriptors::{HAS_FAILED, HUNG_UP, PEER_WRITES_NO_MORE};
use crate::wait::Wait;

const CONNECT_MS: u64 = 6000;
const NO_PROGRESS_MS: u64 = 20_000;
const LARGEST_COPY: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Stream(pub(super) u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Unreachable,
    Refused,
    TimedOut,
    NoRoom,
    PortIsUsed,
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    Read,
    Write,
    Both,
}

impl Network {
    fn entry(&mut self, stream: Stream) -> Option<(&mut Entry, &mut Wire)> {
        let entry = self.connections.iter_mut().find(|entry| entry.id == stream.0)?;
        Some((entry, &mut self.wire))
    }

    fn answer(&mut self, stream: Stream) -> Option<Result<(), Failure>> {
        let Some((Entry { connection, .. }, _)) = self.entry(stream) else { return Some(Err(Failure::Refused)) };
        match connection.end() {
            _ if connection.is_asking() => None,
            None => Some(Ok(())),
            Some(End::Refused | End::Reset) => Some(Err(Failure::Refused)),
            Some(End::Finished | End::TimedOut) => Some(Err(Failure::TimedOut)),
        }
    }

    fn write(&mut self, stream: Stream, data: &[u8], now: u64) -> Option<usize> {
        let (Entry { route, connection, .. }, wire) = self.entry(stream)?;
        connection.takes_data().then(|| connection.write(data, now, &mut |segment| wire.send_segment(route, segment)))
    }

    fn is_readable(&mut self, stream: Stream) -> bool {
        self.entry(stream).is_none_or(|(entry, _)| entry.connection.is_readable())
    }

    fn room_to_write(&mut self, stream: Stream) -> Option<usize> {
        let connection = &self.entry(stream)?.0.connection;
        connection.takes_data().then(|| connection.room_to_write())
    }

    fn look(&mut self, stream: Stream, out: &mut [u8]) -> Read {
        self.entry(stream).map_or(Read::End, |(entry, _)| entry.connection.look(out))
    }

    fn read(&mut self, stream: Stream, out: &mut [u8]) -> Read {
        let Some((Entry { route, connection, .. }, wire)) = self.entry(stream) else { return Read::End };
        connection.read(out, &mut |segment| wire.send_segment(route, segment))
    }
}

static ACCEPTED: AtomicU32 = AtomicU32::new(0);

pub fn times_asked(server: Place) -> u32 {
    with(|network, now| {
        let ready = network.connections.iter().filter(|entry| entry.waits_on(server)).count();
        let asked = network.requests.iter().filter(|request| request.is_for(server, now)).count();
        ACCEPTED.load(Relaxed).wrapping_add((ready + asked) as u32)
    })
}

pub fn has_request(server: Place) -> bool {
    with(|network, now| {
        network.connections.iter().any(|entry| entry.waits_on(server))
            || network.requests.iter().any(|request| request.is_for(server, now))
    })
}

pub fn listen(server: Place) -> Option<()> {
    with(|network, _| {
        if network.listeners.iter().any(|&known| overlap(known, server)) {
            return None;
        }
        network.listeners.try_reserve(1).ok()?;
        network.listeners.push(server);
        Some(())
    })
}

pub fn stop_listening(server: Place) {
    let waiting: Vec<Stream> = with(|network, _| {
        network.listeners.retain(|&known| known != server);
        let entries = network.connections.iter_mut().filter(|entry| entry.is_for(server));
        let leave = |entry: &mut Entry| {
            entry.is_accepted = true;
            Stream(entry.id)
        };
        entries.map(leave).collect()
    });
    waiting.into_iter().for_each(Stream::close);
}

impl Stream {
    pub fn start((to, port): Place, own_port: Option<u16>) -> Result<Self, Failure> {
        if port == 0 {
            return Err(Failure::Refused);
        }
        let route = route_to(to).ok_or(Failure::Unreachable)?;
        let is_answered = with(|network, _| {
            let is_inside = network.wire.route_inside(to).is_some();
            !is_inside || network.listeners.iter().any(|&server| takes_in(server, (to, port)))
        });
        if !is_answered && !server::is_expected_back(port) {
            return Err(Failure::Refused);
        }
        with(|network, now| {
            let is_same = |entry: &Entry| (entry.route.to, entry.port, Some(entry.own_port)) == (to, port, own_port);
            if network.connections.iter().any(is_same) {
                return Err(Failure::PortIsUsed);
            }
            network.ask_for_connection(route, own_port, port, now).map(Self).ok_or(Failure::NoRoom)
        })
    }

    pub fn keep(self) {
        with(|network, _| {
            if let Some((entry, _)) = network.entry(self) {
                entry.ends_at = None;
            }
        });
    }

    pub fn answer(self) -> Option<Result<(), Failure>> {
        with(|network, _| network.answer(self))
    }

    pub fn wait_for_answer(self) -> Result<(), Failure> {
        wait(CONNECT_MS, |network, _| network.answer(self)).unwrap_or(Err(Failure::TimedOut))
    }

    pub fn connect(to: Address, port: u16) -> Result<Self, Failure> {
        let stream = Self::start((to, port), None)?;
        match stream.wait_for_answer() {
            Ok(()) => stream.keep(),
            Err(failure) => {
                stream.close();
                return Err(failure);
            }
        }
        Ok(stream)
    }

    pub fn accept(server: Place, most_ms: u64) -> Option<Self> {
        let accepted = wait(most_ms, |network, now| network.accept(server, now)).map(Self);
        ACCEPTED.fetch_add(u32::from(accepted.is_some()), Relaxed);
        accepted
    }

    /// The copy is because a program that unmaps `out` meanwhile would end here with the network locked. It is made
    /// after the wait, because a task that is stopped while it waits never gives back what it holds.
    pub fn read(self, out: &mut [u8], most_ms: u64) -> Read {
        self.take(out, most_ms, false)
    }

    pub fn take(self, out: &mut [u8], most_ms: u64, stays: bool) -> Read {
        if wait_unless(is_called_away, most_ms, |network, _| network.is_readable(self).then_some(())).is_none() {
            return Read::Nothing;
        }
        let Some(mut part) = zeroed(out.len().min(self.unread()).min(LARGEST_COPY)) else { return Read::Nothing };
        let read = with(|network, _| if stays { network.look(self, &mut part) } else { network.read(self, &mut part) });
        if let Read::Data(len) = read {
            out[..len].copy_from_slice(&part[..len]);
        }
        read
    }

    pub fn write(self, data: &[u8]) -> Option<()> {
        (self.write_as(data, Wait::Join)? == data.len()).then_some(())
    }

    pub fn write_as(self, data: &[u8], how: Wait) -> Option<usize> {
        let most_ms = if how == Wait::GiveUp { 0 } else { NO_PROGRESS_MS };
        let mut done = 0;
        while done < data.len() {
            let room = wait_unless(is_called_away, most_ms, |network, _| match network.room_to_write(self) {
                Some(0) => None,
                room => Some(room),
            });
            let room = match room {
                Some(room) => room?,
                None if how == Wait::GiveUp || is_called_away() => break,
                None => return None,
            };
            let rest = &data[done..];
            let part = copy(&rest[..rest.len().min(room).min(LARGEST_COPY)])?;
            done += with(|network, now| network.write(self, &part, now))?;
        }
        Some(done)
    }

    pub fn limit(self, rooms: Rooms) {
        with(|network, _| {
            if let Some((entry, _)) = network.entry(self) {
                entry.connection.limit(rooms);
            }
        });
    }

    pub fn shut_down(self, ends: Ends) {
        with(|network, now| {
            let Some((Entry { route, connection, .. }, wire)) = network.entry(self) else { return };
            if ends != Ends::Write {
                connection.stop_reading();
            }
            if ends != Ends::Read {
                connection.close_after_sending(now, &mut |segment| wire.send_segment(route, segment));
            }
        });
    }

    pub fn close(self) {
        self.close_as(Close::AfterSending);
    }

    pub fn close_as(self, how: Close) {
        with(|network, now| {
            let Some((Entry { route, connection, ends_at, is_closed, .. }, wire)) = network.entry(self) else { return };
            connection.close(how, now, &mut |segment| wire.send_segment(route, segment));
            (*ends_at, *is_closed) = (Some(now + ABANDONED_MS), true);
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

    pub fn times_arrived(self) -> u32 {
        self.ask(0, |entry| entry.connection.received_to())
    }

    pub fn is_readable(self) -> bool {
        with(|network, _| network.is_readable(self))
    }

    pub fn ended(self) -> u32 {
        self.ask(HUNG_UP | PEER_WRITES_NO_MORE, |Entry { connection, .. }| {
            let ends = match connection.has_peer_ended_and_own() {
                [true, true] => HUNG_UP | PEER_WRITES_NO_MORE,
                [true, false] => PEER_WRITES_NO_MORE,
                _ => 0,
            };
            ends | if connection.has_untold_failure() { HAS_FAILED } else { 0 }
        })
    }

    pub fn take_failure(self) -> Option<Failure> {
        with(|network, _| match network.entry(self)?.0.connection.take_failure()? {
            End::TimedOut => Some(Failure::TimedOut),
            _ => Some(Failure::Reset),
        })
    }

    pub fn is_writable(self) -> bool {
        self.ask(true, |Entry { connection, .. }| {
            connection.room_to_write() > 0 || !connection.takes_data() && !connection.is_asking()
        })
    }

    pub fn own_place(self) -> Option<Place> {
        self.ask(None, |entry| Some((entry.route.own, entry.own_port)))
    }

    pub fn peer(self) -> Option<Place> {
        self.ask(None, |entry| entry.connection.is_open().then_some((entry.route.to, entry.port)))
    }
}
