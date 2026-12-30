use alloc::collections::VecDeque;

use super::{Flags, LARGEST_PART, Ranges, Segment, Sequence, copy_out};

pub const ROOM: usize = 256 * 1024;
const FIRST_WINDOW: usize = 10 * LARGEST_PART;
const FIRST_TIMEOUT_MS: u64 = 1000;
const TIMEOUTS_MS: core::ops::RangeInclusive<u64> = 200..=5000;
const MOST_REPEATS: u32 = 8;
const REPEATS_THAT_MEAN_LOSS: usize = 3;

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

pub type Send<'a> = &'a mut dyn FnMut(Sequence, u8, &[u8]);

pub struct Sender {
    first: Sequence,
    next: Sequence,
    sent_end: Sequence,
    from_first_on: VecDeque<u8>,
    most_kept: usize,
    finish: Finish,
    window: usize,
    congestion: usize,
    threshold: usize,
    same_answers: usize,
    is_recovering: bool,
    lost_before: Sequence,
    repeated_end: Sequence,
    sent_before_repeat: Sequence,
    late_at: Option<u64>,
    repeats: u32,
    largest_part: usize,
    waits_for_whole_parts: bool,
    held_back_until: Option<u64>,
    waits_since: Option<u64>,
    timeout_ms: u64,
    usual_ms: Option<(u64, u64)>,
    measures: Option<(Sequence, u64)>,
}

impl Sender {
    pub fn new(first: Sequence, window: usize) -> Self {
        Self {
            first,
            next: first,
            sent_end: first,
            from_first_on: VecDeque::new(),
            most_kept: ROOM,
            finish: Finish::No,
            window,
            congestion: FIRST_WINDOW,
            threshold: ROOM,
            same_answers: 0,
            is_recovering: false,
            lost_before: first,
            repeated_end: first,
            sent_before_repeat: first,
            late_at: None,
            repeats: 0,
            largest_part: LARGEST_PART,
            waits_for_whole_parts: false,
            held_back_until: None,
            waits_since: None,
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
        self.most_kept.saturating_sub(self.from_first_on.len())
    }

    pub fn limit(&mut self, bytes: usize) {
        self.most_kept = bytes.min(ROOM);
    }

    pub fn send_parts_of(&mut self, bytes: usize) {
        const LEAST: usize = 16;
        self.largest_part = bytes.clamp(LEAST, LARGEST_PART);
    }

    pub fn wait_for_whole_parts(&mut self, waits: bool) {
        self.waits_for_whole_parts = waits;
    }

    pub fn is_idle(&self) -> bool {
        self.from_first_on.is_empty() && self.on_the_way() == 0
    }

    pub fn waits_since(&self) -> Option<u64> {
        self.waits_since
    }

    pub fn has_held_back_long_enough(&self, now: u64) -> bool {
        self.held_back_until.is_some_and(|until| now >= until)
    }

    /// Linux does not hold back the rest for longer either.
    fn holds_back(&mut self, at: usize, len: usize, now: u64) -> bool {
        const LONGEST_MS: u64 = 200;
        let is_rest = len < self.largest_part && at + len == self.from_first_on.len();
        if !self.waits_for_whole_parts || !is_rest || self.finish != Finish::No {
            return false;
        }
        now < *self.held_back_until.get_or_insert(now + LONGEST_MS)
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

    fn waits_for_a_window(&self) -> bool {
        self.window == 0 && self.on_the_way() == 0 && !self.from_first_on.is_empty()
    }

    fn part(&self, at: usize, most: usize) -> ([u8; LARGEST_PART], usize) {
        let mut part = [0; LARGEST_PART];
        let len = copy_out(&self.from_first_on, at, &mut part[..most.min(self.largest_part)]);
        (part, len)
    }

    fn note_sent(&mut self, count: usize, now: u64) {
        let is_new = self.next == self.sent_end;
        self.next = self.next.plus(count);
        if is_new {
            self.measures.get_or_insert((self.next, now));
        }
        self.sent_end = self.sent_end.later(self.next);
        self.late_at.get_or_insert(now + self.timeout_ms);
        self.waits_since.get_or_insert(now);
    }

    /// The end of the usual window rarely falls between two parts. Waiting there until a whole one fits saves many
    /// small ones.
    fn next_len(&self, at: usize) -> usize {
        let left = self.from_first_on.len() - at;
        let arrived = if self.is_recovering { 0 } else { self.same_answers * self.largest_part };
        let (usual, room) = ((self.congestion + arrived).saturating_sub(at), self.window.saturating_sub(at));
        let len = left.min(room).min(self.largest_part);
        if usual >= len {
            len
        } else if at == 0 {
            usual
        } else {
            0
        }
    }

    pub fn push(&mut self, now: u64, send: Send) {
        if self.on_the_way() == 0 {
            self.late_at = None;
        }
        while self.on_the_way() < self.from_first_on.len() {
            let at = self.on_the_way();
            let (part, len) = self.part(at, self.next_len(at));
            if len == 0 || self.holds_back(at, len, now) {
                break;
            }
            self.held_back_until = None;
            send(self.next, Flags::PSH | Flags::ACK, &part[..len]);
            self.note_sent(len, now);
        }
        if self.waits_for_a_window() {
            self.late_at = Some(now + self.timeout_ms);
        }
        if self.finish == Finish::Wanted && self.on_the_way() == self.from_first_on.len() {
            self.finish = Finish::Sent;
            send(self.next, Flags::FIN | Flags::ACK, &[]);
            self.note_sent(1, now);
        }
    }

    /// To a window that is closed goes a single byte. Its answer says whether the window has opened, in case that the
    /// peer's word of it was lost.
    pub fn start_again(&mut self, now: u64, send: Send) {
        self.next = self.first;
        self.measures = None;
        if self.finish == Finish::Sent {
            self.finish = Finish::Wanted;
        }
        if self.waits_for_a_window() {
            let (part, _) = self.part(0, 1);
            send(self.next, Flags::PSH | Flags::ACK, &part[..1]);
            self.next = self.next.plus(1);
            self.sent_end = self.sent_end.later(self.next);
            self.late_at = Some(now + self.timeout_ms);
        } else {
            self.push(now, send);
        }
    }

    pub fn is_recovering(&self) -> bool {
        self.is_recovering
    }

    /// A peer that says nothing about what arrived behind the gap has only lost the first part for sure. When something
    /// arrived that left after the last repeat, that repeat was lost as well.
    pub fn repeat_lost(&mut self, arrived: &Ranges, now: u64, send: Send) {
        let distance = |sequence: Sequence| usize::try_from(sequence.since(self.first)).unwrap_or(0);
        let ranges = arrived.map(|range| range.map(|(start, end)| (distance(start), distance(end))));
        let ranges = || ranges.iter().flatten().copied();
        if ranges().any(|(_, end)| end > distance(self.sent_before_repeat)) {
            self.repeated_end = self.first;
        }
        let most = self.on_the_way().min(self.from_first_on.len());
        let end = ranges().map(|(start, _)| start).max().unwrap_or(self.largest_part).min(most);
        let mut at = distance(self.repeated_end);
        while at < end {
            if let Some((_, behind)) = ranges().find(|&(start, end)| (start..end).contains(&at)) {
                at = behind;
                continue;
            }
            let gap_end = ranges().map(|(start, _)| start).filter(|&start| start > at).min().unwrap_or(end).min(end);
            let (part, len) = self.part(at, gap_end - at);
            send(self.first.plus(at), Flags::PSH | Flags::ACK, &part[..len]);
            at += len;
            self.repeated_end = self.first.plus(at);
            self.sent_before_repeat = self.sent_end;
            self.measures = None;
            self.late_at = Some(now + self.timeout_ms);
        }
    }

    pub fn gives_up(&self) -> bool {
        self.repeats > MOST_REPEATS
    }

    pub fn has_timed_out(&mut self, now: u64) -> bool {
        let is_late = self.late_at.is_some_and(|late_at| now >= late_at);
        if is_late && self.on_the_way() > 0 {
            self.threshold = (self.on_the_way() / 2).max(2 * self.largest_part);
            self.congestion = self.largest_part;
            self.is_recovering = false;
            self.lost_before = self.sent_end;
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
    }

    fn usual_timeout_ms(&self) -> u64 {
        let ms = self.usual_ms.map_or(FIRST_TIMEOUT_MS, |(usual, spread)| usual + 4 * spread);
        ms.clamp(*TIMEOUTS_MS.start(), *TIMEOUTS_MS.end())
    }

    pub fn acknowledge(&mut self, segment: &Segment, window: usize, now: u64) -> Acknowledged {
        let new = segment.acknowledged.since(self.first);
        if new < 0 || segment.acknowledged.is_after(self.sent_end) {
            return Acknowledged::NothingThatWasSent;
        }
        self.repeats = 0;
        let says_the_same = window == self.window || segment.options.ranges[0].is_some();
        self.window = window;
        if new > 0 {
            self.move_on(segment.acknowledged, new as usize, now);
        } else if self.on_the_way() > 0 && says_the_same && segment.data.is_empty() && !segment.flags.has(Flags::FIN) {
            self.count_same_answer();
        }
        Acknowledged::Something
    }

    fn move_on(&mut self, first: Sequence, count: usize, now: u64) {
        if count > self.from_first_on.len() {
            self.finish = Finish::Seen;
        }
        self.from_first_on.drain(..count.min(self.from_first_on.len()));
        self.first = first;
        self.next = self.next.later(first);
        for past in [&mut self.lost_before, &mut self.repeated_end, &mut self.sent_before_repeat] {
            *past = past.later(first);
        }
        self.same_answers = 0;
        self.congestion = match () {
            () if self.is_recovering && self.lost_before.is_after(first) => {
                (self.congestion.saturating_sub(count) + self.largest_part).max(self.largest_part)
            }
            () if core::mem::take(&mut self.is_recovering) => self.threshold,
            () if self.congestion < self.threshold => self.congestion + count,
            () => self.congestion + (self.largest_part * self.largest_part / self.congestion).max(1),
        }
        .min(ROOM);
        if let Some((_, start)) = self.measures.take_if(|(measured, _)| !measured.is_after(first)) {
            self.measure(now.saturating_sub(start));
        }
        self.timeout_ms = self.usual_timeout_ms();
        self.late_at = (self.on_the_way() > 0).then_some(now + self.timeout_ms);
        self.waits_since = (self.on_the_way() > 0).then_some(now);
    }

    /// Parts that were sent again after a timeout bring equal answers too, and those say nothing about a new loss.
    fn count_same_answer(&mut self) {
        self.same_answers += 1;
        if self.is_recovering {
            self.congestion = (self.congestion + self.largest_part).min(ROOM);
            return;
        }
        let others = self.on_the_way().div_ceil(self.largest_part) - 1;
        let is_enough = others > 0 && self.same_answers >= REPEATS_THAT_MEAN_LOSS.min(others);
        if is_enough && !self.lost_before.is_after(self.first) {
            self.threshold = (self.on_the_way() / 2).max(2 * self.largest_part);
            self.congestion = self.threshold + 3 * self.largest_part;
            self.is_recovering = true;
            self.lost_before = self.sent_end;
        }
    }
}

#[cfg(test)]
impl Sender {
    pub fn congestion(&self) -> (usize, usize) {
        (self.congestion, self.threshold)
    }
}
