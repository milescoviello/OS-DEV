pub const HZ: u64 = 1_193_182;
pub const BYTES: usize = 112;
const NS_PER_SECOND: u64 = 1_000_000_000;
const CHANNELS: usize = 3;
const CHANNEL_BYTES: usize = 24;
const SPEAKER: usize = 2;

#[derive(Clone, Copy, Debug)]
struct Channel {
    count: u32,
    latched: Option<u16>,
    reads_high: bool,
    status: Option<u8>,
    first_byte: Option<u8>,
    bytes_used: u8,
    mode: u8,
    counts_in_tens: bool,
    gate: bool,
    started: u64,
}

fn ticks_in(ns: u64) -> u64 {
    (u128::from(ns) * u128::from(HZ) / u128::from(NS_PER_SECOND)) as u64
}

fn ns_of(ticks: u64) -> u64 {
    (u128::from(ticks) * u128::from(NS_PER_SECOND)).div_ceil(u128::from(HZ)) as u64
}

impl Channel {
    const fn new(gate: bool) -> Self {
        Self {
            count: 0x1_0000,
            latched: None,
            reads_high: false,
            status: None,
            first_byte: None,
            bytes_used: 3,
            mode: 3,
            counts_in_tens: false,
            gate,
            started: 0,
        }
    }

    fn passed(&self, now: u64) -> u64 {
        ticks_in(now.saturating_sub(self.started))
    }

    fn value(&self, now: u64) -> u16 {
        let (count, passed) = (u64::from(self.count), self.passed(now));
        let left = match self.mode {
            0 | 1 | 4 | 5 => count.wrapping_sub(passed),
            3 => count - 2 * passed % count,
            _ => count - passed % count,
        };
        left as u16
    }

    fn output(&self, now: u64) -> bool {
        let (count, passed) = (u64::from(self.count), self.passed(now));
        match self.mode {
            0 => passed >= count,
            1 => passed < count,
            2 => !(passed + 1).is_multiple_of(count),
            3 => passed % count < count.div_ceil(2),
            _ => passed != count,
        }
    }

    fn load(&mut self, count: u32, now: u64) {
        self.count = if count == 0 { 0x1_0000 } else { count };
        self.started = now;
    }

    fn write(&mut self, value: u8, now: u64) -> bool {
        let count = match (self.bytes_used, self.first_byte.take()) {
            (1, _) => value.into(),
            (2, _) => u32::from(value) << 8,
            (_, Some(first)) => u32::from(first) | u32::from(value) << 8,
            (_, None) => {
                self.first_byte = Some(value);
                return false;
            }
        };
        self.load(count, now);
        true
    }

    fn read(&mut self, now: u64) -> u8 {
        if let Some(status) = self.status.take() {
            return status;
        }
        let [low, high] = self.latched.unwrap_or_else(|| self.value(now)).to_le_bytes();
        let is_high = self.bytes_used == 2 || self.bytes_used == 3 && self.reads_high;
        if self.bytes_used == 3 {
            self.reads_high = !self.reads_high;
        }
        if self.bytes_used != 3 || is_high {
            self.latched = None;
        }
        if is_high { high } else { low }
    }

    fn latch(&mut self, now: u64) {
        self.latched = self.latched.or(Some(self.value(now)));
    }

    fn latch_status(&mut self, now: u64) {
        let output = u8::from(self.output(now)) << 7;
        let bits = self.bytes_used << 4 | self.mode << 1 | u8::from(self.counts_in_tens);
        self.status = self.status.or(Some(output | bits));
    }

    fn set_gate(&mut self, is_high: bool, now: u64) {
        if is_high && !self.gate && matches!(self.mode, 1 | 2 | 3 | 5) {
            self.started = now;
        }
        self.gate = is_high;
    }
}

#[derive(Clone, Debug)]
pub struct Pit {
    channels: [Channel; CHANNELS],
    is_speaker_on: bool,
    next_tick: Option<u64>,
}

impl Pit {
    pub fn new(now: u64) -> Self {
        let mut pit = Self {
            channels: [Channel::new(true), Channel::new(true), Channel::new(false)],
            is_speaker_on: false,
            next_tick: None,
        };
        pit.channels.iter_mut().for_each(|channel| channel.started = now);
        pit
    }

    fn period(&self) -> u64 {
        ns_of(self.channels[0].count.into())
    }

    pub fn next_tick(&self) -> Option<u64> {
        self.next_tick
    }

    pub fn tick(&mut self, now: u64) -> bool {
        const LONG_PAUSE_NS: u64 = 1_000_000_000;
        let Some(due) = self.next_tick.filter(|&due| due <= now) else { return false };
        let is_periodic = matches!(self.channels[0].mode, 2 | 3);
        self.next_tick = is_periodic.then(|| {
            let next = due + self.period();
            if now > next + LONG_PAUSE_NS { now + self.period() } else { next }
        });
        true
    }

    fn control(&mut self, value: u8, now: u64) {
        const READ_BACK: usize = 3;
        let which = usize::from(value >> 6);
        if which == READ_BACK {
            let chosen = self.channels.iter_mut().zip(1..).filter(|(_, bit)| value >> bit & 1 != 0);
            for (channel, _) in chosen {
                if value & 0x20 == 0 {
                    channel.latch(now);
                }
                if value & 0x10 == 0 {
                    channel.latch_status(now);
                }
            }
            return;
        }
        let channel = &mut self.channels[which];
        let access = value >> 4 & 3;
        if access == 0 {
            return channel.latch(now);
        }
        let mode = value >> 1 & 7;
        *channel = Channel {
            bytes_used: access,
            mode: if mode > 5 { mode & 3 } else { mode },
            counts_in_tens: value & 1 != 0,
            first_byte: None,
            reads_high: false,
            ..*channel
        };
    }

    pub fn write(&mut self, port: u16, value: u8, now: u64) -> bool {
        match port {
            0x40 => {
                if self.channels[0].write(value, now) {
                    self.next_tick = Some(now + self.period());
                }
            }
            0x41 | 0x42 => _ = self.channels[usize::from(port - 0x40)].write(value, now),
            0x43 => self.control(value, now),
            0x61 => {
                self.is_speaker_on = value & 2 != 0;
                self.channels[SPEAKER].set_gate(value & 1 != 0, now);
            }
            _ => return false,
        }
        true
    }

    pub fn read(&mut self, port: u16, now: u64) -> Option<u8> {
        const REFRESH_NS: u64 = 15_085;
        Some(match port {
            0x40..=0x42 => self.channels[usize::from(port - 0x40)].read(now),
            0x43 => 0,
            0x61 => {
                let speaker = &self.channels[SPEAKER];
                let refresh = !(now / REFRESH_NS).is_multiple_of(2);
                u8::from(speaker.gate)
                    | u8::from(self.is_speaker_on) << 1
                    | u8::from(refresh) << 4
                    | u8::from(speaker.output(now)) << 5
            }
            _ => return None,
        })
    }

    /// The form of `struct kvm_pit_state2`, whose times are of a clock that a guest never sees.
    pub fn to_bytes(&self) -> [u8; BYTES] {
        let mut bytes = [0; BYTES];
        for (channel, place) in self.channels.iter().zip(bytes.as_chunks_mut::<CHANNEL_BYTES>().0) {
            place[..4].copy_from_slice(&channel.count.to_le_bytes());
            place[4..6].copy_from_slice(&channel.latched.unwrap_or(0).to_le_bytes());
            let access = if channel.bytes_used == 3 && channel.reads_high { 4 } else { channel.bytes_used };
            let writes = if channel.first_byte.is_some() { 4 } else { channel.bytes_used };
            place[6..16].copy_from_slice(&[
                if channel.latched.is_some() { channel.bytes_used } else { 0 },
                channel.status.is_some().into(),
                channel.status.unwrap_or(0),
                access,
                writes,
                channel.first_byte.unwrap_or(0),
                channel.bytes_used,
                channel.mode,
                channel.counts_in_tens.into(),
                channel.gate.into(),
            ]);
            place[16..24].copy_from_slice(&channel.started.to_le_bytes());
        }
        bytes
    }

    pub fn load(&mut self, bytes: &[u8; BYTES], now: u64) {
        for (channel, place) in self.channels.iter_mut().zip(bytes.as_chunks::<CHANNEL_BYTES>().0) {
            let count = u32::from_le_bytes([place[0], place[1], place[2], place[3]]);
            *channel = Channel {
                count: if (1..=0x1_0000).contains(&count) { count } else { 0x1_0000 },
                latched: (place[6] != 0).then_some(u16::from_le_bytes([place[4], place[5]])),
                reads_high: place[9] == 4,
                status: (place[7] != 0).then_some(place[8]),
                first_byte: (place[10] == 4).then_some(place[11]),
                bytes_used: if matches!(place[12], 1..=3) { place[12] } else { 3 },
                mode: place[13].min(5),
                counts_in_tens: place[14] != 0,
                gate: place[15] != 0,
                started: now,
            };
        }
        let has_count = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) != 0;
        self.next_tick = has_count.then(|| now + self.period());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    #[test]
    fn the_first_channel_ticks_again_and_again() {
        let mut pit = Pit::new(0);
        assert_eq!(pit.next_tick(), None);
        for (port, value) in [(0x43, 0x34), (0x40, (1193_u16 & 0xFF) as u8), (0x40, (1193_u16 >> 8) as u8)] {
            assert!(pit.write(port, value, 0));
        }
        let due = pit.next_tick().unwrap();
        assert!((999_800..1_000_000).contains(&due), "{due}");
        assert!(!pit.tick(due - 1) && pit.tick(3 * MS) && pit.tick(3 * MS) && pit.tick(3 * MS) && !pit.tick(3 * MS));
    }

    #[test]
    fn one_shot_ticks_once() {
        let mut pit = Pit::new(0);
        pit.write(0x43, 0x30, 0);
        pit.write(0x40, 0, 0);
        assert_eq!(pit.next_tick(), None, "only half of the count is there");
        pit.write(0x40, 0x10, 0);
        assert!(pit.tick(10 * MS) && !pit.tick(100 * MS));
    }

    #[test]
    fn a_wait_through_the_speaker_channel_ends() {
        let mut pit = Pit::new(0);
        pit.write(0x61, 0, 0);
        for (port, value) in [(0x43, 0xB0), (0x42, 0x9C), (0x42, 0x2E), (0x61, 1)] {
            pit.write(port, value, 0);
        }
        assert_eq!(pit.read(0x61, 9 * MS).unwrap() & 0x20, 0);
        assert_eq!(pit.read(0x61, 11 * MS).unwrap() & 0x21, 0x21);
    }

    #[test]
    fn a_latched_count_stands_still_until_it_is_read() {
        let mut pit = Pit::new(0);
        for (port, value) in [(0x43, 0x34), (0x40, 0), (0x40, 0)] {
            pit.write(port, value, 0);
        }
        pit.write(0x43, 0x00, MS);
        let both = [pit.read(0x40, 5 * MS).unwrap(), pit.read(0x40, 9 * MS).unwrap()];
        assert_eq!(u16::from_le_bytes(both), (0x1_0000 - 1193) as u16);
        pit.write(0x43, 0xE2, MS);
        assert_eq!(pit.read(0x40, MS).unwrap() & 0x3F, 0x34, "its status");
        let mut other = Pit::new(0);
        other.load(&pit.to_bytes(), 5 * MS);
        assert_eq!((other.channels[0].mode, other.next_tick()), (2, Some(5 * MS + pit.period())));
    }
}
