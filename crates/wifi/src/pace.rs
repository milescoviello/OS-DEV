use alloc::vec::Vec;

use crate::bytes::Bytes;
use crate::channels::Channel;
use crate::half;
use crate::modes::{Kind, Mode, Width};

pub const FIRST_SENDER: u32 = 1 << 14;
const BOTH_SENDERS: u32 = 3 << 14;
const IS_SLOW: u32 = 1 << 9;
const IS_HIGH: u32 = 1 << 8;
const IS_VERY_HIGH: u32 = 1 << 26;
const HAS_SHORT_GAPS: u32 = 1 << 13;
const WIDTH_SHIFT: u32 = 11;
const TRIES: usize = 16;

const MBIT_6_TO_54: [u32; 8] = [13, 15, 5, 7, 9, 11, 1, 3];
const STREAMS_AND_STEPS: [(u8, u8); 16] = [
    (1, 0),
    (1, 1),
    (1, 2),
    (1, 3),
    (1, 4),
    (1, 5),
    (1, 6),
    (1, 7),
    (1, 8),
    (1, 9),
    (2, 4),
    (2, 5),
    (2, 6),
    (2, 7),
    (2, 8),
    (2, 9),
];

pub fn slowest(channel: Channel) -> u32 {
    const ONE_MBIT: u32 = 10 | IS_SLOW;
    const SIX_MBIT: u32 = 13;
    FIRST_SENDER | if channel.is_2_ghz() { ONE_MBIT } else { SIX_MBIT }
}

/// Two streams carry the same as one with less than half the steps, so with both the highest ones of one are left out.
fn speeds(mode: &Mode) -> impl Iterator<Item = (u8, u8)> {
    const TOO_FAST_FOR_20_MHZ: u8 = 9;
    const HIGHEST_BESIDE_TWO_STREAMS: u8 = 7;
    let &Mode { streams: most, best_step, width, .. } = mode;
    STREAMS_AND_STEPS.into_iter().filter(move |&(streams, step)| {
        streams <= most
            && step < best_step[usize::from(streams) - 1]
            && (width > Width::Mhz20 || step < TOO_FAST_FOR_20_MHZ)
            && (streams == most || step <= HIGHEST_BESIDE_TWO_STREAMS)
    })
}

fn code(mode: &Mode, streams: u8, step: u8, is_whole_width: bool) -> u32 {
    let senders = if streams > 1 { BOTH_SENDERS } else { FIRST_SENDER };
    let speed = match mode.kind {
        Kind::VeryHigh => IS_VERY_HIGH | u32::from(streams - 1) << 4 | u32::from(step),
        _ => IS_HIGH | u32::from(streams - 1) << 3 | u32::from(step),
    };
    let gaps = if mode.has_short_gaps { HAS_SHORT_GAPS } else { 0 };
    let shape = if is_whole_width { (mode.width as u32) << WIDTH_SHIFT | gaps } else { 0 };
    senders | speed | shape
}

/// The card goes through this list until a frame gets through: at the speed twice, then each slower one, and at last
/// the slowest of all.
fn tries(channel: Channel, mode: &Mode, speed: usize) -> (Vec<u32>, u8) {
    const TWICE: usize = 2;
    const WITH_WHOLE_WIDTH: usize = 4;
    let mut all = Vec::new();
    let mut last_with_two = 0;
    if mode.kind == Kind::Old {
        all.extend(MBIT_6_TO_54[..=speed.min(MBIT_6_TO_54.len() - 1)].iter().rev().map(|code| code | FIRST_SENDER));
        all.insert(0, all[0]);
    } else if let Some((streams, step)) = speeds(mode).nth(speed) {
        let steps = core::iter::repeat_n(step, TWICE).chain((0..step).rev());
        all.extend(steps.enumerate().map(|(at, step)| code(mode, streams, step, at < WITH_WHOLE_WIDTH)));
        last_with_two = if streams > 1 { all.len() } else { 0 };
    }
    all.resize(TRIES, slowest(channel));
    (all, last_with_two as u8)
}

pub fn rates(channel: Channel, mode: &Mode, speed: usize) -> Vec<u8> {
    const LONGEST_US: u16 = 4000;
    let (all, last_with_two) = tries(channel, mode, speed);
    let start = Bytes::default().zeros(4).u8(0).u8(last_with_two).u8(1).u8(3).zeros(4);
    all.into_iter().fold(start.u16(LONGEST_US).u8(3).u8(0x3F).zeros(4), Bytes::u32).zeros(4).0
}

/// Finds the fastest speed at which most frames get through at once. After a try that failed it waits longer before
/// the next one.
pub struct Pace {
    speed: usize,
    fastest: usize,
    sent: u32,
    late: u32,
    good_rounds: u32,
    patience: u32,
    is_trying: bool,
}

impl Pace {
    pub fn new(mode: &Mode) -> Self {
        let count = if mode.kind == Kind::Old { MBIT_6_TO_54.len() } else { speeds(mode).count() };
        Self { speed: count / 2, fastest: count - 1, sent: 0, late: 0, good_rounds: 0, patience: 1, is_trying: false }
    }

    pub fn speed(&self) -> usize {
        self.speed
    }

    fn slow_down(&mut self) -> bool {
        const MOST_PATIENCE: u32 = 128;
        self.patience = if self.is_trying { (self.patience * 2).min(MOST_PATIENCE) } else { 1 };
        (self.is_trying, self.good_rounds) = (false, 0);
        let is_slowest = self.speed == 0;
        self.speed = self.speed.saturating_sub(1);
        !is_slowest
    }

    fn speed_up(&mut self) -> bool {
        self.good_rounds += 1;
        if self.is_trying {
            (self.is_trying, self.patience) = (false, 1);
        }
        if self.good_rounds < self.patience || self.speed == self.fastest {
            return false;
        }
        (self.is_trying, self.good_rounds) = (true, 0);
        self.speed += 1;
        true
    }

    pub fn note(&mut self, sent: u32, late: u32) -> bool {
        const ROUND: u32 = 32;
        const TOO_MANY: u32 = ROUND / 3;
        self.sent += sent;
        self.late += late;
        if self.late > TOO_MANY.max(self.sent / 3) {
            (self.sent, self.late) = (0, 0);
            return self.slow_down();
        }
        if self.sent < ROUND {
            return false;
        }
        let is_good = self.late <= self.sent / 8;
        (self.sent, self.late) = (0, 0);
        is_good && self.speed_up()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sent {
    pub count: u8,
    pub is_late: bool,
    pub next: u16,
}

pub fn sent(data: &[u8]) -> Option<Sent> {
    const STATES: usize = 36;
    const DONE: [u8; 2] = [1, 2];
    let &[count, _, _, more_tries, ..] = data else { return None };
    let is_late = more_tries > 0 || !DONE.contains(data.get(STATES)?);
    let next = half(data.get(STATES + usize::from(count) * 4..)?)? & 0xFFF;
    Some(Sent { count, is_late, next })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Confirmed {
    pub queue: u16,
    pub next: u16,
    pub sent: u8,
    pub arrived: u8,
}

pub fn confirmed(data: &[u8]) -> Option<Confirmed> {
    let [queue, next] = [half(data.get(20..)?)?, half(data.get(22..)?)? & 0xFFF];
    Some(Confirmed { queue, next, sent: *data.get(24)?, arrived: *data.get(25)? })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHANNEL: Channel = Channel { number: 36, is_quiet: false, widest: Width::Mhz80 };

    fn mode(kind: Kind, width: Width, streams: u8) -> Mode {
        let best_step = if kind == Kind::VeryHigh { [10, 10] } else { [8, 8] };
        Mode { kind, width, streams, best_step, has_short_gaps: true, ..Mode::default() }
    }

    #[test]
    fn the_card_gets_slower_speeds_behind_the_wanted_one() {
        let (all, last_with_two) = tries(CHANNEL, &Mode::default(), 7);
        assert_eq!(all[..3], [3, 3, 1].map(|code| code | FIRST_SENDER));
        assert_eq!((all.len(), all[8], all[15], last_with_two), (16, 13 | FIRST_SENDER, 13 | FIRST_SENDER, 0));

        let fast = mode(Kind::VeryHigh, Width::Mhz80, 2);
        assert_eq!(speeds(&fast).last(), Some((2, 9)));
        let (all, last_with_two) = tries(CHANNEL, &fast, speeds(&fast).count() - 1);
        let wide = IS_VERY_HIGH | BOTH_SENDERS | 2 << WIDTH_SHIFT | HAS_SHORT_GAPS | 1 << 4;
        assert_eq!(all[..5], [wide | 9, wide | 9, wide | 8, wide | 7, IS_VERY_HIGH | BOTH_SENDERS | 1 << 4 | 6]);
        assert_eq!((last_with_two, all[10], all[11]), (11, IS_VERY_HIGH | BOTH_SENDERS | 1 << 4, slowest(CHANNEL)));

        let one = mode(Kind::High, Width::Mhz20, 1);
        assert_eq!(speeds(&one).last(), Some((1, 7)));
        assert_eq!(
            tries(CHANNEL, &one, 0).0[..3],
            [IS_HIGH | HAS_SHORT_GAPS | FIRST_SENDER, IS_HIGH | HAS_SHORT_GAPS | FIRST_SENDER, slowest(CHANNEL)]
        );
        assert_eq!(speeds(&mode(Kind::VeryHigh, Width::Mhz20, 1)).last(), Some((1, 8)));
        assert_eq!(rates(CHANNEL, &fast, 3).len(), 88);
    }

    #[test]
    fn the_pace_settles_where_frames_get_through() {
        for limit in 0..14 {
            let mut pace = Pace::new(&mode(Kind::VeryHigh, Width::Mhz80, 2));
            let (mut at_limit, mut above) = (0, 0);
            for _ in 0..20_000 {
                let speed = pace.speed();
                at_limit += u32::from(speed == limit);
                above += u32::from(speed > limit);
                pace.note(1, u32::from(speed > limit));
            }
            assert!(at_limit > 18_500 && above < 1000, "{limit}: {at_limit} at it and {above} above");
        }
    }

    #[test]
    fn the_answer_to_a_frame_says_how_often_it_was_sent() {
        let answer = [&[1, 0, 0, 2][..], &[0; 32], &[1, 0, 9, 10, 0x23, 0xF1, 0, 0]].concat();
        assert_eq!(sent(&answer), Some(Sent { count: 1, is_late: true, next: 0x123 }));
        assert_eq!(sent(&answer[..41]), None);
        let answer = [&[0; 20][..], &[10, 0, 0x23, 1, 30, 28, 0, 0]].concat();
        assert_eq!(confirmed(&answer), Some(Confirmed { queue: 10, next: 0x123, sent: 30, arrived: 28 }));
    }
}
