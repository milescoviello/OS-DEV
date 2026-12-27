use crate::bytes::Bytes;
use crate::channels::Channel;
use crate::frames::Elements;
use crate::half;

const HIGH: u8 = 45;
const HIGH_NOW: u8 = 61;
const VERY_HIGH: u8 = 191;
const VERY_HIGH_NOW: u8 = 192;
const OF_VENDOR: u8 = 221;
const PRIORITIES: [u8; 4] = [0x00, 0x50, 0xF2, 2];

const NO_POWER_SAVING: u16 = 3 << 2;
const HAS_40_MHZ: u16 = 1 << 1;
const SHORT_GAPS_AT_20_MHZ: u16 = 1 << 5;
const SHORT_GAPS_AT_40_MHZ: u16 = 1 << 6;
const SHORT_GAPS_AT_80_MHZ: u32 = 1 << 5;
const LONGEST_GROUP: u8 = 3;
const FOUR_US_BETWEEN: u8 = 5 << 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    #[default]
    Old,
    High,
    VeryHigh,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Width {
    #[default]
    Mhz20,
    Mhz40,
    Mhz80,
}

/// 802.11n is `High`, and 802.11ac is `VeryHigh`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mode {
    pub kind: Kind,
    pub width: Width,
    pub place_of_first: u8,
    pub streams: u8,
    pub best_step: [u8; 2],
    pub has_short_gaps: bool,
    pub longest_group: u8,
    pub between_frames: u8,
    pub needs_protection: bool,
}

/// The channel that beacons come on is one part of a wide one. The card counts the parts from the middle outwards.
fn place_of(first: u8, middle: u8) -> Option<u8> {
    match i16::from(first) - i16::from(middle) {
        -2 => Some(0),
        -6 => Some(1),
        2 => Some(4),
        6 => Some(5),
        _ => None,
    }
}

fn very_high_steps(steps: u16) -> [u8; 2] {
    [steps & 3, steps >> 2 & 3].map(|most| match most {
        0 => 8,
        1 => 9,
        2 => 10,
        _ => 0,
    })
}

impl Mode {
    /// Without priorities a network has no fast modes, whatever else it announces.
    pub fn best(channel: Channel, elements: &[u8], own_streams: u8) -> Self {
        let find = |wanted| Elements(elements).find(|(kind, _)| *kind == wanted).map(|(_, data)| data);
        let has_priorities = Elements(elements).any(|(kind, data)| kind == OF_VENDOR && data.starts_with(&PRIORITIES));
        if !has_priorities {
            return Self::default();
        }
        Self::high(channel, find(HIGH), find(HIGH_NOW))
            .map(|high| high.very_high(channel, find(VERY_HIGH), find(VERY_HIGH_NOW)).unwrap_or(high))
            .map(|mode| Self { streams: mode.streams.min(own_streams), ..mode })
            .unwrap_or_default()
    }

    fn high(channel: Channel, able: Option<&[u8]>, now: Option<&[u8]>) -> Option<Self> {
        let (able, now) = (able?, now?);
        let abilities = half(able)?;
        let &[_, _, groups, first_stream, second_stream, ..] = able else { return None };
        let &[_, place, protection, ..] = now else { return None };
        let (width, place_of_first) = match place & 3 {
            _ if channel.is_2_ghz() || channel.widest < Width::Mhz40 || abilities & HAS_40_MHZ == 0 => {
                (Width::Mhz20, 0)
            }
            1 => (Width::Mhz40, 0),
            3 => (Width::Mhz40, 4),
            _ => (Width::Mhz20, 0),
        };
        let short_gaps = if width == Width::Mhz40 { SHORT_GAPS_AT_40_MHZ } else { SHORT_GAPS_AT_20_MHZ };
        (first_stream == 0xFF).then_some(Self {
            kind: Kind::High,
            width,
            place_of_first,
            streams: if second_stream == 0xFF { 2 } else { 1 },
            best_step: [8, 8],
            has_short_gaps: abilities & short_gaps != 0,
            longest_group: groups & 3,
            between_frames: groups >> 2 & 7,
            needs_protection: protection & 3 != 0,
        })
    }

    fn very_high(self, channel: Channel, able: Option<&[u8]>, now: Option<&[u8]>) -> Option<Self> {
        let able = able.filter(|_| !channel.is_2_ghz())?;
        let abilities = crate::word(able)?;
        let best_step = very_high_steps(half(able.get(4..)?)?);
        let place = now
            .filter(|now| channel.widest >= Width::Mhz80 && now.first() == Some(&1))
            .and_then(|now| place_of(channel.number, *now.get(1)?));
        let wide = place.map(|place_of_first| Self {
            width: Width::Mhz80,
            place_of_first,
            has_short_gaps: abilities & SHORT_GAPS_AT_80_MHZ != 0,
            ..self
        });
        (best_step[0] > 0).then_some(Self {
            kind: Kind::VeryHigh,
            streams: if best_step[1] > 0 { 2 } else { 1 },
            best_step,
            longest_group: (abilities >> 23 & 7) as u8,
            ..wide.unwrap_or(self)
        })
    }

    pub fn has_priorities(&self) -> bool {
        self.kind != Kind::Old
    }

    pub fn name(&self) -> &'static str {
        match self.kind {
            Kind::Old => "802.11a/b/g",
            Kind::High => "802.11n",
            Kind::VeryHigh => "802.11ac",
        }
    }
}

pub fn own_elements(mode: &Mode, own_streams: u8) -> alloc::vec::Vec<u8> {
    const EVERY_STEP: u8 = 0xFF;
    const SENDS_LIKE_IT_RECEIVES: u8 = 1;
    const UP_TO_STEP_9: u16 = 0b10;
    const NO_STREAM: u16 = 0b11;
    let start = Bytes::default();
    if mode.kind == Kind::Old {
        return start.0;
    }
    let second = if own_streams > 1 { EVERY_STEP } else { 0 };
    let abilities = NO_POWER_SAVING | HAS_40_MHZ | SHORT_GAPS_AT_20_MHZ | SHORT_GAPS_AT_40_MHZ;
    let high = start.u8(HIGH).u8(26).u16(abilities).u8(LONGEST_GROUP | FOUR_US_BETWEEN).u8(EVERY_STEP).u8(second);
    let high = high.zeros(10).u8(SENDS_LIKE_IT_RECEIVES).zeros(3 + 2 + 4 + 1);
    let all = if mode.kind == Kind::VeryHigh {
        let steps = |stream: u8| if stream < own_streams { UP_TO_STEP_9 } else { NO_STREAM };
        let steps = (0..8).map(|stream| steps(stream) << (stream * 2)).sum();
        let abilities = SHORT_GAPS_AT_80_MHZ | u32::from(LONGEST_GROUP) << 23;
        high.u8(VERY_HIGH).u8(12).u32(abilities).u16(steps).u16(0).u16(steps).u16(0)
    } else {
        high
    };
    all.u8(OF_VENDOR).u8(7).all(&PRIORITIES).u8(0).u8(1).u8(0).0
}

#[cfg(test)]
mod tests {
    use std::vec::Vec;

    use super::*;

    const WITH_PRIORITIES: [u8; 9] = [221, 7, 0x00, 0x50, 0xF2, 2, 1, 1, 0];

    fn high(abilities: u16, place: u8) -> Vec<u8> {
        let mut able = Bytes::default().u8(HIGH).u8(26).u16(abilities).u8(0x17).u8(0xFF).u8(0xFF).zeros(21).0;
        able.extend([HIGH_NOW, 22, 36, place, 1]);
        able.extend([0; 19]);
        [&able, &WITH_PRIORITIES[..]].concat()
    }

    fn very_high(width: u8, middle: u8) -> Vec<u8> {
        let able = Bytes::default().u8(VERY_HIGH).u8(12).u32(7 << 23 | 1 << 5).u16(0xFFF9).zeros(6);
        able.u8(VERY_HIGH_NOW).u8(5).u8(width).u8(middle).u8(0).u16(0xFFFC).0
    }

    fn channel(number: u8, widest: Width) -> Channel {
        Channel { number, is_quiet: false, widest }
    }

    #[test]
    fn the_best_mode_that_both_sides_have_is_used() {
        let everything = [high(0x6E, 5), very_high(1, 42)].concat();
        let best = |number, widest, elements: &[u8], streams| Mode::best(channel(number, widest), elements, streams);
        let mode = best(36, Width::Mhz80, &everything, 2);
        assert_eq!((mode.kind, mode.width, mode.place_of_first), (Kind::VeryHigh, Width::Mhz80, 1));
        assert_eq!((mode.streams, mode.best_step, mode.has_short_gaps), (2, [9, 10], true));
        assert_eq!((mode.longest_group, mode.between_frames, mode.needs_protection), (7, 5, true));
        assert_eq!(best(36, Width::Mhz80, &everything, 1).streams, 1);
        let mode = best(36, Width::Mhz40, &everything, 2);
        assert_eq!((mode.kind, mode.width, mode.place_of_first), (Kind::VeryHigh, Width::Mhz40, 0));
        let mode = best(40, Width::Mhz80, &high(0x6E, 7), 2);
        assert_eq!((mode.kind, mode.width, mode.place_of_first), (Kind::High, Width::Mhz40, 4));
        let mode = best(6, Width::Mhz40, &everything, 2);
        assert_eq!((mode.kind, mode.width, mode.has_short_gaps), (Kind::High, Width::Mhz20, true));
        assert_eq!(best(36, Width::Mhz80, &everything[..everything.len() - 16], 2).kind, Kind::High);
    }

    #[test]
    fn the_first_part_of_a_wide_channel_has_its_place() {
        assert_eq!([36, 40, 44, 48].map(|first| place_of(first, 42)), [Some(1), Some(0), Some(4), Some(5)]);
        assert_eq!((place_of(36, 50), place_of(149, 155)), (None, Some(1)));
    }

    #[test]
    fn without_priorities_or_with_cut_elements_the_mode_is_old() {
        let whole = high(0x6E, 5);
        let best = |elements: &[u8]| Mode::best(channel(36, Width::Mhz80), elements, 2);
        assert_eq!(best(&whole[..whole.len() - WITH_PRIORITIES.len()]), Mode::default());
        assert_eq!(best(&[&[HIGH, 3, 0x6E, 0, 0x17, HIGH_NOW, 1, 36][..], &WITH_PRIORITIES].concat()), Mode::default());
        assert_eq!(best(&[]), Mode::default());
    }

    #[test]
    fn a_request_names_what_this_side_can_do() {
        let mode = |kind| Mode { kind, ..Mode::default() };
        assert!(own_elements(&mode(Kind::Old), 2).is_empty());
        let high = own_elements(&mode(Kind::High), 2);
        assert_eq!((high.len(), &high[..7]), (28 + 9, &[HIGH, 26, 0x6E, 0, 0x17, 0xFF, 0xFF][..]));
        let very_high = own_elements(&mode(Kind::VeryHigh), 1);
        assert_eq!(
            (very_high.len(), &very_high[28..38]),
            (28 + 14 + 9, &[191, 12, 0x20, 0, 0x80, 1, 0xFE, 0xFF, 0, 0][..])
        );
        assert_eq!((very_high[6], &very_high[42..]), (0, &[221, 7, 0x00, 0x50, 0xF2, 2, 0, 1, 0][..]));
    }
}
