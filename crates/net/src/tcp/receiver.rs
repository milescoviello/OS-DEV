use alloc::collections::VecDeque;
use alloc::vec::Vec;

use super::{Flags, Segment, Sequence};

const ROOM: usize = 65_535;
/// Overlapping pieces could take far more memory than the window allows.
const MOST_TOO_EARLY: usize = 128;

struct Piece {
    start: Sequence,
    data: Vec<u8>,
}

#[derive(PartialEq, Eq)]
pub enum Answer {
    None,
    Acknowledge,
}

pub struct Receiver {
    next: Sequence,
    ready: VecDeque<u8>,
    too_early: Vec<Piece>,
    ends_at: Option<Sequence>,
    is_finished: bool,
    is_stopped: bool,
}

impl Receiver {
    pub fn new(next: Sequence) -> Self {
        Self {
            next,
            ready: VecDeque::new(),
            too_early: Vec::new(),
            ends_at: None,
            is_finished: false,
            is_stopped: false,
        }
    }

    pub fn next(&self) -> Sequence {
        self.next
    }

    pub fn unread(&self) -> usize {
        self.ready.len()
    }

    pub fn is_finished(&self) -> bool {
        self.is_finished
    }

    pub fn stop(&mut self) {
        self.is_stopped = true;
    }

    pub fn has_no_more(&self) -> bool {
        self.is_finished || self.is_stopped
    }

    pub fn window(&self) -> u16 {
        (ROOM - self.ready.len()) as u16
    }

    pub fn expects(&self, sequence: Sequence) -> bool {
        (0..=i32::from(self.window())).contains(&sequence.since(self.next))
    }

    pub fn read(&mut self, out: &mut [u8]) -> usize {
        let len = self.ready.len().min(out.len());
        self.ready.drain(..len).zip(out).for_each(|(byte, to)| *to = byte);
        len
    }

    fn add_ready(&mut self, start: Sequence, data: &[u8]) {
        let known = usize::try_from(self.next.since(start)).unwrap_or(0);
        let Some(new) = data.get(known..) else { return };
        let new = &new[..new.len().min(self.window().into())];
        if self.ready.try_reserve(new.len()).is_ok() {
            self.ready.extend(new);
            self.next = self.next.plus(new.len());
        }
    }

    fn keep(&mut self, start: Sequence, data: &[u8]) {
        let end = start.plus(data.len()).since(self.next);
        let place = self.too_early.partition_point(|piece| start.is_after(piece.start));
        let is_known =
            self.too_early.get(place).is_some_and(|piece| piece.start == start && piece.data.len() >= data.len());
        let mut copy = Vec::new();
        let is_full = self.too_early.len() == MOST_TOO_EARLY;
        if is_full || end > self.window().into() || is_known || copy.try_reserve_exact(data.len()).is_err() {
            return;
        }
        copy.extend_from_slice(data);
        if self.too_early.try_reserve(1).is_ok() {
            self.too_early.insert(place, Piece { start, data: copy });
        }
    }

    fn add_what_fits_now(&mut self) {
        while self.too_early.first().is_some_and(|piece| !piece.start.is_after(self.next)) {
            let piece = self.too_early.remove(0);
            self.add_ready(piece.start, &piece.data);
        }
    }

    pub fn take(&mut self, segment: &Segment) -> Answer {
        let end = segment.sequence.plus(segment.data.len());
        if segment.flags.has(Flags::FIN) {
            self.ends_at = Some(end);
        }
        if !segment.data.is_empty() && !self.is_finished {
            if segment.sequence.is_after(self.next) {
                self.keep(segment.sequence, segment.data);
            } else {
                self.add_ready(segment.sequence, segment.data);
                self.add_what_fits_now();
            }
        }
        if self.ends_at == Some(self.next) && !self.is_finished {
            self.is_finished = true;
            self.next = self.next.plus(1);
        }
        let is_empty = segment.data.is_empty() && !segment.flags.has(Flags::FIN);
        if is_empty && segment.sequence.since(self.next) >= 0 { Answer::None } else { Answer::Acknowledge }
    }
}
