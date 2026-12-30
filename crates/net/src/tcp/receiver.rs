use alloc::collections::VecDeque;
use alloc::vec::Vec;

use super::{Flags, Ranges, Segment, Sequence, copy_out};

/// As much as fits into a frame. A peer with that much to send waits for this much room, not for what is sent from here.
const LARGEST_PART_OF_PEER: usize = 1460;
/// Overlapping pieces could take far more memory than the window allows.
const MOST_TOO_EARLY: usize = 2048;

struct Piece {
    start: Sequence,
    data: Vec<u8>,
}

#[derive(PartialEq, Eq)]
pub enum Answer {
    None,
    Soon,
    Now,
}

pub struct Receiver {
    next: Sequence,
    most_room: usize,
    room: usize,
    told_end: Sequence,
    ready: VecDeque<u8>,
    too_early: VecDeque<Piece>,
    newest_early: Sequence,
    ends_at: Option<Sequence>,
    is_finished: bool,
    is_stopped: bool,
}

impl Receiver {
    pub fn new(next: Sequence, room: usize) -> Self {
        Self {
            next,
            most_room: room,
            room,
            told_end: next,
            ready: VecDeque::new(),
            too_early: VecDeque::new(),
            newest_early: next,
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

    pub fn is_stopped(&self) -> bool {
        self.is_stopped
    }

    pub fn brings_news(&self, segment: &Segment) -> bool {
        !segment.data.is_empty() && segment.sequence.plus(segment.data.len()).is_after(self.next)
    }

    pub fn has_no_more(&self) -> bool {
        self.is_finished || self.is_stopped
    }

    fn told(&self) -> usize {
        usize::try_from(self.told_end.since(self.next)).unwrap_or(0)
    }

    /// What a peer was promised stays free for it, also when a program asks for less room afterwards (RFC 9293, 3.8.6).
    pub fn window(&self) -> usize {
        self.room.saturating_sub(self.ready.len()).max(self.told())
    }

    pub fn limit(&mut self, bytes: usize) {
        self.room = self.most_room.min(bytes);
    }

    pub fn note_told(&mut self, most: usize) {
        self.told_end = self.next.plus(self.window().min(most));
    }

    pub fn has_much_more_room(&self) -> bool {
        self.window() >= LARGEST_PART_OF_PEER.max(2 * self.told())
    }

    pub fn ranges(&self) -> Ranges {
        let mut found = Ranges::default();
        let mut pieces =
            self.too_early.iter().map(|piece| (piece.start, piece.start.plus(piece.data.len()))).peekable();
        let mut others = 1;
        while let Some((start, mut end)) = pieces.next() {
            while let Some((_, further)) = pieces.next_if(|(next, _)| !next.is_after(end)) {
                end = if further.is_after(end) { further } else { end };
            }
            let has_newest = !start.is_after(self.newest_early) && end.is_after(self.newest_early);
            if has_newest {
                found[0] = Some((start, end));
            } else if others < found.len() {
                found[others] = Some((start, end));
                others += 1;
            }
        }
        found
    }

    pub fn expects(&self, sequence: Sequence) -> bool {
        usize::try_from(sequence.since(self.next)).is_ok_and(|distance| distance <= self.window())
    }

    pub fn look(&self, out: &mut [u8]) -> usize {
        copy_out(&self.ready, 0, out)
    }

    pub fn read(&mut self, out: &mut [u8]) -> usize {
        let len = self.look(out);
        self.ready.drain(..len);
        len
    }

    fn add_ready(&mut self, start: Sequence, data: &[u8]) {
        let known = usize::try_from(self.next.since(start)).unwrap_or(0);
        let Some(new) = data.get(known..) else { return };
        let new = &new[..new.len().min(self.window())];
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
        let fits = usize::try_from(end).is_ok_and(|end| end <= self.window());
        self.newest_early = start;
        if is_full || !fits || is_known || copy.try_reserve_exact(data.len()).is_err() {
            return;
        }
        copy.extend_from_slice(data);
        if self.too_early.try_reserve(1).is_ok() {
            self.too_early.insert(place, Piece { start, data: copy });
        }
    }

    fn add_what_fits_now(&mut self) {
        while let Some(piece) = self.too_early.pop_front_if(|piece| !piece.start.is_after(self.next)) {
            self.add_ready(piece.start, &piece.data);
        }
    }

    /// A peer finds out about a gap from answers that it gets at once.
    pub fn take(&mut self, segment: &Segment) -> Answer {
        let end = segment.sequence.plus(segment.data.len());
        if segment.flags.has(Flags::FIN) {
            self.ends_at = Some(end);
        }
        let (before, had_gap) = (self.next, !self.too_early.is_empty());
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
        match () {
            () if is_empty && segment.sequence.since(self.next) >= 0 => Answer::None,
            () if self.next.is_after(before) && !had_gap && !self.is_finished => Answer::Soon,
            () => Answer::Now,
        }
    }
}
