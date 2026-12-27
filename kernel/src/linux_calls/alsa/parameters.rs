use crate::audio::FRAMES_PER_SECOND;

pub const SIZE: usize = 608;
const MASKS: usize = 3;
const FIRST_MASK: usize = 4;
const MASK_BYTES: usize = 32;
const FIRST_INTERVAL: usize = 260;
const INTERVALS: usize = 12;
const INTERVAL_BYTES: usize = 12;
const CHANGED: usize = 516;

const BYTES_PER_FRAME: u32 = 4;
const PERIOD_FRAMES: [u32; 2] = [64, 16_384];
const BUFFER_FRAMES: [u32; 2] = [2048, 65_536];
const PERIODS: [u32; 2] = [2, 1024];

const OPEN_MIN: u32 = 1 << 0;
const OPEN_MAX: u32 = 1 << 1;
const IS_WHOLE: u32 = 1 << 2;

/// Interleaved, with and without a mapping; samples of 16 bits; the usual kind of them.
const ALLOWED: [u32; MASKS] = [1 << 0 | 1 << 3, 1 << 2, 1 << 0];

#[derive(Clone, Copy)]
#[repr(usize)]
enum Part {
    SampleBits,
    FrameBits,
    Channels,
    Rate,
    PeriodTime,
    PeriodSize,
    PeriodBytes,
    Periods,
    BufferTime,
    BufferSize,
    BufferBytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range {
    ends: [u64; 2],
    is_open: [bool; 2],
    is_whole: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Impossible;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buffer {
    pub period: u64,
    pub len: u64,
}

pub struct Parameters {
    masks: [u32; MASKS],
    ranges: [Range; INTERVALS],
}

impl Range {
    const fn of([min, max]: [u32; 2]) -> Self {
        Self { ends: [min as u64, max as u64], is_open: [false; 2], is_whole: true }
    }

    fn read(words: [u32; 3]) -> Self {
        let [min, max, flags] = words;
        let is = |flag| flags & flag != 0;
        Self { ends: [min, max].map(u64::from), is_open: [is(OPEN_MIN), is(OPEN_MAX)], is_whole: is(IS_WHOLE) }
    }

    fn words(&self) -> [u32; 3] {
        let [open_min, open_max] = self.is_open;
        let flag = |is_set, flag| if is_set { flag } else { 0 };
        let flags = flag(open_min, OPEN_MIN) | flag(open_max, OPEN_MAX) | flag(self.is_whole, IS_WHOLE);
        let [min, max] = self.ends.map(|end| u32::try_from(end).unwrap_or(u32::MAX));
        [min, max, flags]
    }

    fn narrow(&mut self, other: Self) -> Result<bool, Impossible> {
        let before = *self;
        if other.ends[0] > self.ends[0] {
            (self.ends[0], self.is_open[0]) = (other.ends[0], other.is_open[0]);
        } else if other.ends[0] == self.ends[0] {
            self.is_open[0] |= other.is_open[0];
        }
        if other.ends[1] < self.ends[1] {
            (self.ends[1], self.is_open[1]) = (other.ends[1], other.is_open[1]);
        } else if other.ends[1] == self.ends[1] {
            self.is_open[1] |= other.is_open[1];
        }
        self.is_whole |= other.is_whole;
        if self.is_whole {
            self.ends[0] += u64::from(core::mem::take(&mut self.is_open[0]));
            self.ends[1] = self.ends[1].saturating_sub(core::mem::take(&mut self.is_open[1]).into());
        }
        let [min, max] = self.ends;
        if min > max || min == max && self.is_open != [false; 2] {
            return Err(Impossible);
        }
        Ok(*self != before)
    }

    fn divided(ends: [(u64, u64); 2], is_open: [bool; 2]) -> Self {
        let [(low, by_low), (high, by_high)] = ends;
        let [min, max] = [low.checked_div(by_low).unwrap_or(0), high.checked_div(by_high).unwrap_or(u32::MAX.into())];
        let has_rest = |count: u64, by: u64| by != 0 && !count.is_multiple_of(by);
        let max_rest = has_rest(high, by_high);
        Self {
            ends: [min, max + u64::from(max_rest)],
            is_open: [has_rest(low, by_low) || is_open[0], max_rest || is_open[1]],
            is_whole: false,
        }
    }

    fn scaled(&self, by: u64, over: u64) -> Self {
        Self::divided(self.ends.map(|end| (end.saturating_mul(by), over)), self.is_open)
    }

    fn times(&self, other: &Self) -> Self {
        let is_open = [0, 1].map(|end| self.is_open[end] || other.is_open[end]);
        Self::divided([0, 1].map(|end| (self.ends[end].saturating_mul(other.ends[end]), 1)), is_open)
    }

    fn over(&self, other: &Self) -> Self {
        let is_open = [self.is_open[0] || other.is_open[1], self.is_open[1] || other.is_open[0]];
        Self::divided([(self.ends[0], other.ends[1]), (self.ends[1], other.ends[0])], is_open)
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    bytes[at..].first_chunk().map_or(0, |bytes| u32::from_le_bytes(*bytes))
}

fn put(bytes: &mut [u8], at: usize, word: u32) {
    bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
}

const fn interval_at(index: usize) -> usize {
    FIRST_INTERVAL + index * INTERVAL_BYTES
}

impl Parameters {
    pub fn read(bytes: &[u8; SIZE]) -> Self {
        let mut masks = [0; MASKS];
        masks.iter_mut().enumerate().for_each(|(at, mask)| *mask = word(bytes, FIRST_MASK + at * MASK_BYTES));
        let mut ranges = [Range::of([0, u32::MAX]); INTERVALS];
        for (at, range) in ranges.iter_mut().enumerate() {
            *range = Range::read([0, 4, 8].map(|offset| word(bytes, interval_at(at) + offset)));
        }
        Self { masks, ranges }
    }

    fn at(&self, part: Part) -> &Range {
        &self.ranges[part as usize]
    }

    fn narrow(&mut self, part: Part, range: Range) -> Result<bool, Impossible> {
        self.ranges[part as usize].narrow(range)
    }

    fn apply_rules(&mut self) -> Result<bool, Impossible> {
        const US_AND_FRAMES: (u64, u64) = (125, 6);
        const _: () = assert!(1_000_000 * US_AND_FRAMES.1 == FRAMES_PER_SECOND as u64 * US_AND_FRAMES.0);
        let (us, frames) = US_AND_FRAMES;
        let bytes = BYTES_PER_FRAME.into();
        let mut has_changed = false;
        for [time, size, count] in [
            [Part::PeriodTime, Part::PeriodSize, Part::PeriodBytes],
            [Part::BufferTime, Part::BufferSize, Part::BufferBytes],
        ] {
            has_changed |= self.narrow(count, self.at(size).scaled(bytes, 1))?;
            has_changed |= self.narrow(size, self.at(count).scaled(1, bytes))?;
            has_changed |= self.narrow(time, self.at(size).scaled(us, frames))?;
            has_changed |= self.narrow(size, self.at(time).scaled(frames, us))?;
        }
        has_changed |= self.narrow(Part::BufferSize, self.at(Part::PeriodSize).times(self.at(Part::Periods)))?;
        has_changed |= self.narrow(Part::Periods, self.at(Part::BufferSize).over(self.at(Part::PeriodSize)))?;
        has_changed |= self.narrow(Part::PeriodSize, self.at(Part::BufferSize).over(self.at(Part::Periods)))?;
        Ok(has_changed)
    }

    pub fn refine(&mut self) -> Result<(), Impossible> {
        const MOST_ROUNDS: usize = 64;
        for (mask, allowed) in self.masks.iter_mut().zip(ALLOWED) {
            *mask &= allowed;
            (*mask != 0).then_some(()).ok_or(Impossible)?;
        }
        let fixed = |value: u32| Range::of([value; 2]);
        self.narrow(Part::SampleBits, fixed(16))?;
        self.narrow(Part::FrameBits, fixed(BYTES_PER_FRAME * 8))?;
        self.narrow(Part::Channels, fixed(2))?;
        self.narrow(Part::Rate, fixed(FRAMES_PER_SECOND))?;
        self.narrow(Part::PeriodSize, Range::of(PERIOD_FRAMES))?;
        self.narrow(Part::BufferSize, Range::of(BUFFER_FRAMES))?;
        self.narrow(Part::Periods, Range::of(PERIODS))?;
        for _ in 0..MOST_ROUNDS {
            if !self.apply_rules()? {
                break;
            }
        }
        Ok(())
    }

    fn settle(&mut self, part: Part, takes_largest: bool) -> Result<u64, Impossible> {
        let range = *self.at(part);
        let end = if takes_largest { range.ends[1] - u64::from(range.is_open[1]) } else { range.ends[0] };
        let is_open = [!takes_largest && range.is_open[0], false];
        let choice = Range {
            ends: if is_open[0] { [end, end + 1] } else { [end; 2] },
            is_open: [is_open[0]; 2],
            is_whole: false,
        };
        self.narrow(part, choice)?;
        self.refine()?;
        Ok(self.at(part).ends[0])
    }

    /// Linux takes the shortest periods and then the longest buffer of what is left.
    pub fn choose(&mut self) -> Result<Buffer, Impossible> {
        self.refine()?;
        for mask in &mut self.masks {
            *mask &= mask.wrapping_neg();
        }
        let period = self.settle(Part::PeriodSize, false)?;
        let len = self.settle(Part::BufferSize, true)?;
        Ok(Buffer { period, len })
    }

    pub fn write(&self, bytes: &mut [u8; SIZE]) {
        const HAS_MAPPING: u32 = 1 | 2;
        const IS_INTERLEAVED: u32 = 0x100;
        const MOVES_IN_PIECES: u32 = 0x10;
        const PLAYS_IN_BLOCKS: u32 = 0x1_0000;
        const CAN_PAUSE: u32 = 0x8_0000;
        const FACTS: u32 = HAS_MAPPING | IS_INTERLEAVED | MOVES_IN_PIECES | PLAYS_IN_BLOCKS | CAN_PAUSE;
        let mut changed = 0;
        for (at, &mask) in self.masks.iter().enumerate() {
            let start = FIRST_MASK + at * MASK_BYTES;
            changed |= u32::from(word(bytes, start) != mask) << at;
            bytes[start..start + MASK_BYTES].fill(0);
            put(bytes, start, mask);
        }
        for (at, range) in self.ranges.iter().enumerate() {
            const FIRST_INTERVAL_NUMBER: usize = 8;
            for (offset, new) in [0, 4, 8].into_iter().zip(range.words()) {
                let place = interval_at(at) + offset;
                changed |= u32::from(word(bytes, place) != new) << (FIRST_INTERVAL_NUMBER + at);
                put(bytes, place, new);
            }
        }
        let facts = [0, changed, FACTS, 16, FRAMES_PER_SECOND, 1];
        facts.into_iter().enumerate().for_each(|(at, fact)| put(bytes, CHANGED - 4 + at * 4, fact));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anything() -> [u8; SIZE] {
        let mut bytes = [0; SIZE];
        bytes[FIRST_MASK..FIRST_INTERVAL].fill(0xFF);
        (0..INTERVALS).for_each(|at| put(&mut bytes, interval_at(at) + 4, u32::MAX));
        bytes
    }

    fn want(bytes: &mut [u8; SIZE], part: Part, ends: [u32; 2]) {
        ends.into_iter().enumerate().for_each(|(at, end)| put(bytes, interval_at(part as usize) + at * 4, end));
    }

    #[test]
    fn a_program_without_wishes_learns_what_there_is() {
        let mut bytes = anything();
        let mut parameters = Parameters::read(&bytes);
        parameters.refine().unwrap();
        assert_eq!(parameters.at(Part::Rate).ends, [48_000; 2]);
        assert_eq!(parameters.at(Part::BufferBytes).ends, [8192, 262_144]);
        assert_eq!(parameters.at(Part::PeriodTime).words(), [1333, 341_334, OPEN_MIN | OPEN_MAX]);
        parameters.write(&mut bytes);
        assert_eq!([word(&bytes, FIRST_MASK), word(&bytes, FIRST_MASK + MASK_BYTES)], [9, 4]);
        assert!(word(&bytes, CHANGED) != 0 && word(&bytes, CHANGED + 8) == 16);
        let mut again = Parameters::read(&bytes);
        again.refine().unwrap();
        assert_eq!(again.ranges, parameters.ranges);
    }

    #[test]
    fn wishes_are_met_or_refused() {
        let mut bytes = anything();
        want(&mut bytes, Part::PeriodSize, [1024; 2]);
        want(&mut bytes, Part::Periods, [4; 2]);
        assert_eq!(Parameters::read(&bytes).choose(), Ok(Buffer { period: 1024, len: 4096 }));
        want(&mut bytes, Part::Rate, [44_100; 2]);
        assert_eq!(Parameters::read(&bytes).refine(), Err(Impossible));
        let mut bytes = anything();
        want(&mut bytes, Part::BufferTime, [100_000, 100_000]);
        assert_eq!(Parameters::read(&bytes).choose().map(|buffer| buffer.len), Ok(4800));
        assert_eq!(Parameters::read(&anything()).choose(), Ok(Buffer { period: 64, len: 65_536 }));
    }
}
