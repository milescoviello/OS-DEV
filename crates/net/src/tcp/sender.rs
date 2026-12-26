use alloc::collections::VecDeque;

use super::{Flags, LARGEST_PART, Segment, Sequence};

const ROOM: usize = 64 * 1024;
const FIRST_WINDOW: usize = 10 * LARGEST_PART;
const FIRST_TIMEOUT_MS: u64 = 1000;
const TIMEOUTS_MS: core::ops::RangeInclusive<u64> = 300..=5000;
const MOST_REPEATS: u32 = 8;
const REPEATS_THAT_MEAN_LOSS: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Finish {
    No,
    Wanted,
    Sent,
    Seen,
}

#[derive(PartialEq, Eq)]
pub enum Acknowledged {
    Something,
    NothingThatWasSent,
}

type Send<'a> = &'a mut dyn FnMut(Sequence, u8, &[u8]);

pub struct Sender {
    first: Sequence,
    next: Sequence,
    from_first_on: VecDeque<u8>,
    finish: Finish,
    window: usize,
    congestion: usize,
    threshold: usize,
    same_answers: u32,
    is_recovering: bool,
    has_to_repeat: bool,
    late_at: Option<u64>,
    repeats: u32,
    timeout_ms: u64,
    usual_ms: Option<(u64, u64)>,
    measures: Option<(Sequence, u64)>,
}

impl Sender {
    pub fn new(first: Sequence, window: usize) -> Self {
        Self {
            first,
            next: first,
            from_first_on: VecDeque::new(),
            finish: Finish::No,
            window,
            congestion: FIRST_WINDOW,
            threshold: ROOM,
            same_answers: 0,
            is_recovering: false,
            has_to_repeat: false,
            late_at: None,
            repeats: 0,
            timeout_ms: FIRST_TIMEOUT_MS,
            usual_ms: None,
            measures: None,
        }
    }

    pub fn first(&self) -> Sequence {
        self.first
    }

    pub fn next(&self) -> Sequence {
        self.next
    }

    pub fn room(&self) -> usize {
        ROOM - self.from_first_on.len()
    }

    pub fn has_finished(&self) -> bool {
        self.finish == Finish::Seen
    }

    pub fn takes_more(&self) -> bool {
        self.finish == Finish::No
    }

    pub fn finish(&mut self) {
        if self.finish == Finish::No {
            self.finish = Finish::Wanted;
        }
    }

    pub fn add(&mut self, data: &[u8]) -> usize {
        let len = data.len().min(self.room());
        if self.finish != Finish::No || self.from_first_on.try_reserve(len).is_err() {
            return 0;
        }
        self.from_first_on.extend(&data[..len]);
        len
    }

    fn on_the_way(&self) -> usize {
        self.next.since(self.first).max(0) as usize
    }

    /// What does not fit is lost at the peer, and only a timeout would bring it again.
    fn may_be_on_the_way(&self) -> usize {
        self.congestion.min(self.window)
    }

    fn waits_for_a_window(&self) -> bool {
        self.window == 0 && self.on_the_way() == 0 && !self.from_first_on.is_empty()
    }

    fn part(&self, at: usize, most: usize) -> ([u8; LARGEST_PART], usize) {
        let mut part = [0; LARGEST_PART];
        let len = (self.from_first_on.len() - at).min(most).min(LARGEST_PART);
        part.iter_mut().zip(self.from_first_on.range(at..at + len)).for_each(|(to, byte)| *to = *byte);
        (part, len)
    }

    pub fn push(&mut self, now: u64, send: Send) {
        let most = self.may_be_on_the_way();
        if self.on_the_way() == 0 {
            self.late_at = None;
        }
        while self.on_the_way() < self.from_first_on.len().min(most) {
            let at = self.on_the_way();
            let (part, len) = self.part(at, most - at);
            send(self.next, Flags::PSH | Flags::ACK, &part[..len]);
            self.next = self.next.plus(len);
            self.measures.get_or_insert((self.next, now));
            self.late_at.get_or_insert(now + self.timeout_ms);
        }
        if self.waits_for_a_window() {
            self.late_at = Some(now + self.timeout_ms);
        }
        if self.finish == Finish::Wanted && self.on_the_way() == self.from_first_on.len() {
            self.finish = Finish::Sent;
            send(self.next, Flags::FIN | Flags::ACK, &[]);
            self.next = self.next.plus(1);
            self.late_at.get_or_insert(now + self.timeout_ms);
        }
    }

    /// To a window that is closed goes a single byte. Its answer says whether the window has opened, in case that the peer's
    /// word of it was lost.
    pub fn repeat(&mut self, now: u64, send: Send) {
        if self.waits_for_a_window() {
            let (part, _) = self.part(0, 1);
            send(self.next, Flags::PSH | Flags::ACK, &part[..1]);
            self.next = self.next.plus(1);
            self.late_at = Some(now + self.timeout_ms);
            return;
        }
        let end = self.on_the_way().min(self.from_first_on.len());
        for at in (0..end).step_by(LARGEST_PART) {
            let (part, len) = self.part(at, end - at);
            send(self.first.plus(at), Flags::PSH | Flags::ACK, &part[..len]);
        }
        if self.finish == Finish::Sent {
            send(self.first.plus(self.from_first_on.len()), Flags::FIN | Flags::ACK, &[]);
        }
        self.has_to_repeat = false;
        self.measures = None;
        self.late_at = Some(now + self.timeout_ms);
    }

    pub fn has_to_repeat(&self) -> bool {
        self.has_to_repeat
    }

    pub fn gives_up(&self) -> bool {
        self.repeats > MOST_REPEATS
    }

    pub fn has_timed_out(&mut self, now: u64) -> bool {
        let is_late = self.late_at.is_some_and(|late_at| now >= late_at);
        if is_late && self.on_the_way() > 0 {
            self.threshold = (self.on_the_way() / 2).max(2 * LARGEST_PART);
            self.congestion = LARGEST_PART;
            self.is_recovering = false;
            self.timeout_ms = (self.timeout_ms * 2).min(*TIMEOUTS_MS.end());
            self.repeats += 1;
        }
        is_late
    }

    fn measure(&mut self, ms: u64) {
        let (usual, spread) = match self.usual_ms {
            None => (ms, ms / 2),
            Some((usual, spread)) => ((7 * usual + ms) / 8, (3 * spread + usual.abs_diff(ms)) / 4),
        };
        self.usual_ms = Some((usual, spread));
        self.timeout_ms = (usual + 4 * spread).clamp(*TIMEOUTS_MS.start(), *TIMEOUTS_MS.end());
    }

    pub fn acknowledge(&mut self, segment: &Segment, now: u64) -> Acknowledged {
        let (on_the_way, window) = (self.on_the_way(), usize::from(segment.window));
        let new = segment.acknowledged.since(self.first);
        if new < 0 || new as usize > on_the_way {
            return Acknowledged::NothingThatWasSent;
        }
        self.repeats = 0;
        let is_same = window == self.window;
        self.window = window;
        if new > 0 {
            self.move_on(segment.acknowledged, new as usize, now);
        } else if on_the_way > 0 && is_same && segment.data.is_empty() && !segment.flags.has(Flags::FIN) {
            self.count_same_answer(on_the_way);
        }
        Acknowledged::Something
    }

    fn move_on(&mut self, first: Sequence, count: usize, now: u64) {
        if count > self.from_first_on.len() {
            self.finish = Finish::Seen;
        }
        self.from_first_on.drain(..count.min(self.from_first_on.len()));
        self.first = first;
        self.same_answers = 0;
        self.congestion = match () {
            () if core::mem::take(&mut self.is_recovering) => self.threshold,
            () if self.congestion < self.threshold => self.congestion + count.min(LARGEST_PART),
            () => self.congestion + (LARGEST_PART * LARGEST_PART / self.congestion).max(1),
        }
        .min(ROOM);
        if let Some((_, start)) = self.measures.take_if(|(measured, _)| !measured.is_after(first)) {
            self.measure(now.saturating_sub(start));
        }
        self.late_at = (self.on_the_way() > 0).then_some(now + self.timeout_ms);
    }

    fn count_same_answer(&mut self, on_the_way: usize) {
        self.same_answers += 1;
        if self.same_answers == REPEATS_THAT_MEAN_LOSS {
            self.threshold = (on_the_way / 2).max(2 * LARGEST_PART);
            self.congestion = self.threshold + 3 * LARGEST_PART;
            (self.is_recovering, self.has_to_repeat) = (true, true);
        } else if self.is_recovering {
            self.congestion = (self.congestion + LARGEST_PART).min(ROOM);
        }
    }
}

#[cfg(test)]
impl Sender {
    pub fn congestion(&self) -> (usize, usize) {
        (self.congestion, self.threshold)
    }
}
