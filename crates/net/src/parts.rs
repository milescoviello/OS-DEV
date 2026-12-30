use alloc::vec::Vec;

use crate::Address;
use crate::wire::{Packet, Part};

const MOST_WAITING: usize = 16;
const MOST_PIECES: usize = 128;
const LONGEST: usize = 65_515;
const KEPT_MS: u64 = 30_000;

struct Piece {
    start: usize,
    data: Vec<u8>,
}

impl Piece {
    fn end(&self) -> usize {
        self.start + self.data.len()
    }
}

struct Waiting {
    of: (Address, Address, u8, u16),
    pieces: Vec<Piece>,
    len: Option<usize>,
    since: u64,
}

#[derive(Default)]
pub struct Parts(Vec<Waiting>);

impl Waiting {
    /// Pieces that overlap are an old way to get something past a filter, so the message is given up then.
    fn add(&mut self, start: usize, data: &[u8], is_last: bool) -> Option<()> {
        let end = start.checked_add(data.len()).filter(|&end| end <= LONGEST)?;
        let place = self.pieces.partition_point(|piece| piece.start < start);
        let is_free = self.pieces[..place].last().is_none_or(|before| before.end() <= start)
            && self.pieces.get(place).is_none_or(|after| end <= after.start);
        let is_in_steps = is_last || data.len().is_multiple_of(8);
        (is_free && is_in_steps && !data.is_empty() && self.pieces.len() < MOST_PIECES).then_some(())?;
        let mut own = Vec::new();
        own.try_reserve_exact(data.len()).ok()?;
        own.extend_from_slice(data);
        self.pieces.try_reserve(1).ok()?;
        self.pieces.insert(place, Piece { start, data: own });
        if is_last {
            self.len = Some(end);
        }
        self.len.is_none_or(|len| self.pieces.last().is_some_and(|last| last.end() <= len)).then_some(())
    }

    fn whole(&self) -> Option<Vec<u8>> {
        let len = self.len.filter(|&len| self.pieces.iter().map(|piece| piece.data.len()).sum::<usize>() == len)?;
        let mut whole = Vec::new();
        whole.try_reserve_exact(len).ok()?;
        self.pieces.iter().for_each(|piece| whole.extend_from_slice(&piece.data));
        Some(whole)
    }
}

impl Parts {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn add(&mut self, packet: &Packet, part: &Part, now: u64) -> Option<Vec<u8>> {
        self.0.retain(|waiting| now.saturating_sub(waiting.since) < KEPT_MS);
        let of = (packet.from, packet.to, packet.protocol, part.number);
        let index = match self.0.iter().position(|waiting| waiting.of == of) {
            Some(index) => index,
            None => {
                if self.0.len() == MOST_WAITING {
                    self.0.remove(0);
                }
                self.0.try_reserve(1).ok()?;
                self.0.push(Waiting { of, pieces: Vec::new(), len: None, since: now });
                self.0.len() - 1
            }
        };
        if self.0[index].add(part.start, part.data, part.is_last).is_none() {
            self.0.remove(index);
            return None;
        }
        let whole = self.0[index].whole()?;
        self.0.remove(index);
        Some(whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{Content, Frame, Marks, Received, Route, message_of, parse};

    const ROUTE: Route = Route {
        marks: Marks::USUAL,
        own_mac: [1; 6],
        own: Address([10, 0, 2, 15]),
        mac: [2; 6],
        to: Address([10, 0, 2, 2]),
    };

    fn send(number: u16, len: usize) -> (Vec<u8>, Vec<Vec<u8>>) {
        let data: Vec<u8> = (0..len).map(|at| (at * 7) as u8).collect();
        let frames = Frame::udp_in_parts(&ROUTE, number, 1000, 2000, &data).unwrap();
        (data, frames.map(|frame| frame.bytes().to_vec()).collect())
    }

    fn receive(parts: &mut Parts, frame: &[u8], now: u64) -> Option<Vec<u8>> {
        let Some(Received::Ip(packet)) = parse(frame) else { panic!("not a packet") };
        let Content::Part(part) = &packet.content else { panic!("not a part") };
        let whole = parts.add(&packet, part, now)?;
        match message_of(packet.from, packet.to, packet.protocol, &whole) {
            Some(Content::Udp { from_port: 1000, to_port: 2000, data }) => Some(data.to_vec()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_message_comes_together_in_any_order() {
        for len in [1473, 2952, 2953, 9000, 65_507] {
            let (data, mut frames) = send(7, len);
            assert_eq!(frames.len(), (len + 8).div_ceil(1480));
            frames.reverse();
            let mut parts = Parts::new();
            let (last, others) = frames.split_last().unwrap();
            assert!(others.iter().all(|frame| receive(&mut parts, frame, 0).is_none()));
            assert_eq!(receive(&mut parts, last, 0), Some(data));
            assert!(parts.0.is_empty());
        }
        assert!(Frame::udp_in_parts(&ROUTE, 1, 1, 2, &[0; 65_508]).is_none());
    }

    #[test]
    fn messages_do_not_mix_and_do_not_wait_forever() {
        let ((first, one), (second, other)) = (send(1, 3000), send(2, 4000));
        let mut parts = Parts::new();
        let mixed: Vec<_> = other[..2].iter().chain(&one).chain(&other[2..]).collect();
        let whole: Vec<_> = mixed.into_iter().filter_map(|frame| receive(&mut parts, frame, 5)).collect();
        assert_eq!(whole, [first, second]);
        assert!(receive(&mut parts, &one[0], 0).is_none() && receive(&mut parts, &one[1], KEPT_MS).is_none());
        assert!(receive(&mut parts, &one[2], KEPT_MS).is_none() && parts.0.len() == 1);
    }

    #[test]
    fn a_piece_that_comes_twice_gives_the_message_up() {
        let (_, frames) = send(3, 3000);
        let mut parts = Parts::new();
        assert!(receive(&mut parts, &frames[0], 0).is_none() && receive(&mut parts, &frames[0], 0).is_none());
        assert!(parts.0.is_empty());
        for number in 0..40 {
            receive(&mut parts, &send(number, 3000).1[0], 0);
        }
        assert_eq!(parts.0.len(), MOST_WAITING);
    }
}
