use crate::messages::{Audience, Kind, Message, kind_of};

const WORDS: usize = 64;
pub const BYTES: usize = 1024;

const ID: usize = 0x2;
const VERSION: usize = 0x3;
const TASK_PRIORITY: usize = 0x8;
const PROCESSOR_PRIORITY: usize = 0xA;
const END: usize = 0xB;
const LOGICAL_NAME: usize = 0xD;
const LOGICAL_FORM: usize = 0xE;
const SPURIOUS: usize = 0xF;
const IN_SERVICE: usize = 0x10;
const LEVELS: usize = 0x18;
const REQUESTED: usize = 0x20;
const ERRORS: usize = 0x28;
const COMMAND: usize = 0x30;
const COMMAND_TARGET: usize = 0x31;
const TIMER: usize = 0x32;
const LINE_0: usize = 0x35;
const LINE_1: usize = 0x36;
const ERROR_ENTRY: usize = 0x37;
const START_COUNT: usize = 0x38;
const CURRENT_COUNT: usize = 0x39;
const DIVIDER: usize = 0x3E;

const MASKED: u32 = 1 << 16;
const PERIODIC: u32 = 1 << 17;
const TURNED_ON: u32 = 1 << 8;
const SIX_ENTRIES_OLD_STYLE: u32 = 0x5_0014;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Nothing,
    Send(Message),
    Ended { vector: u8 },
}

#[derive(Clone, Debug)]
pub struct LocalApic {
    words: [u32; WORDS],
    next_tick: Option<u64>,
}

fn bit_of(vector: u8) -> (usize, u32) {
    (usize::from(vector) / 32, 1 << (vector % 32))
}

impl LocalApic {
    pub fn new(number: u8) -> Self {
        let mut apic = Self { words: [0; WORDS], next_tick: None };
        apic.reset(number);
        apic
    }

    pub fn reset(&mut self, number: u8) {
        *self = Self { words: [0; WORDS], next_tick: None };
        self.words[ID] = u32::from(number) << 24;
        self.words[VERSION] = SIX_ENTRIES_OLD_STYLE;
        self.words[LOGICAL_FORM] = u32::MAX;
        self.words[SPURIOUS] = 0xFF;
        self.words[TIMER..=ERROR_ENTRY].fill(MASKED);
    }

    pub fn number(&self) -> u8 {
        (self.words[ID] >> 24) as u8
    }

    fn highest(&self, first: usize) -> Option<u8> {
        (0..8).rev().find_map(|at| {
            let word = self.words[first + at];
            (word != 0).then(|| (32 * at as u32 + 31 - word.leading_zeros()) as u8)
        })
    }

    fn has(&self, first: usize, vector: u8) -> bool {
        let (at, bit) = bit_of(vector);
        self.words[first + at] & bit != 0
    }

    fn set(&mut self, first: usize, vector: u8, is_set: bool) {
        let (at, bit) = bit_of(vector);
        if is_set {
            self.words[first + at] |= bit;
        } else {
            self.words[first + at] &= !bit;
        }
    }

    pub fn is_on(&self) -> bool {
        self.words[SPURIOUS] & TURNED_ON != 0
    }

    fn priority(&self) -> u32 {
        let (task, served) = (self.words[TASK_PRIORITY] & 0xFF, self.highest(IN_SERVICE).map_or(0, u32::from));
        if task >> 4 >= served >> 4 { task } else { served & 0xF0 }
    }

    pub fn task_priority(&self) -> u8 {
        self.words[TASK_PRIORITY] as u8
    }

    pub fn set_task_priority(&mut self, priority: u8) {
        self.words[TASK_PRIORITY] = priority.into();
    }

    pub fn accept(&mut self, vector: u8, is_level: bool) {
        self.set(LEVELS, vector, is_level);
        self.set(REQUESTED, vector, true);
    }

    pub fn next_interrupt(&self) -> Option<u8> {
        self.highest(REQUESTED).filter(|&vector| self.is_on() && u32::from(vector) >> 4 > self.priority() >> 4)
    }

    pub fn start_service(&mut self, vector: u8) {
        self.set(REQUESTED, vector, false);
        self.set(IN_SERVICE, vector, true);
    }

    fn end_service(&mut self) -> Effect {
        let Some(vector) = self.highest(IN_SERVICE) else { return Effect::Nothing };
        self.set(IN_SERVICE, vector, false);
        if self.has(LEVELS, vector) { Effect::Ended { vector } } else { Effect::Nothing }
    }

    /// The old interrupt controller reaches a CPU through this line, or past an APIC that is off.
    pub fn lets_old_controller_through(&self) -> bool {
        !self.is_on() || self.words[LINE_0] & MASKED == 0 && kind_of(self.words[LINE_0] >> 8) == Kind::External
    }

    pub fn takes_line_1_as_nmi(&self) -> bool {
        self.words[LINE_1] & MASKED == 0 && kind_of(self.words[LINE_1] >> 8) == Kind::Nmi
    }

    pub fn is_meant(&self, audience: Audience, is_sender: bool) -> bool {
        const FLAT: u32 = 0xF;
        match audience {
            Audience::Sender => is_sender,
            Audience::Everyone => true,
            Audience::Others => !is_sender,
            Audience::Named { number: 0xFF, .. } => true,
            Audience::Named { number, is_logical: false } => number == self.number(),
            Audience::Named { number, is_logical: true } => {
                let name = (self.words[LOGICAL_NAME] >> 24) as u8;
                if self.words[LOGICAL_FORM] >> 28 == FLAT {
                    name & number != 0
                } else {
                    name >> 4 == number >> 4 && name & number & 0xF != 0
                }
            }
        }
    }

    fn divider(&self) -> u64 {
        let bits = self.words[DIVIDER];
        let power = ((bits & 3 | bits >> 1 & 4) + 1) & 7;
        1 << power
    }

    fn period(&self) -> u64 {
        u64::from(self.words[START_COUNT]) * self.divider()
    }

    fn is_periodic(&self) -> bool {
        self.words[TIMER] & PERIODIC != 0
    }

    fn start_timer(&mut self, now: u64) {
        self.next_tick = (self.period() > 0).then(|| now + self.period());
    }

    fn current_count(&self, now: u64) -> u32 {
        self.next_tick.map_or(0, |next| (next.saturating_sub(now) / self.divider()) as u32)
    }

    pub fn next_tick(&self) -> Option<u64> {
        self.next_tick
    }

    /// Ticks that a guest missed follow each other, so that one that counts them keeps its time. After a long pause it
    /// gets no flood of them.
    pub fn tick(&mut self, now: u64) -> bool {
        const LONG_PAUSE_NS: u64 = 1_000_000_000;
        let Some(due) = self.next_tick.filter(|&due| due <= now) else { return false };
        self.next_tick = self.is_periodic().then(|| {
            let next = due + self.period();
            if now > next + LONG_PAUSE_NS { now + self.period() } else { next }
        });
        let entry = self.words[TIMER];
        let is_wanted = entry & MASKED == 0 && self.is_on();
        if is_wanted {
            self.accept(entry as u8, false);
        }
        is_wanted
    }

    pub fn read(&self, offset: u64, now: u64) -> u32 {
        match offset as usize >> 4 {
            PROCESSOR_PRIORITY => self.priority(),
            CURRENT_COUNT => self.current_count(now),
            word => self.words.get(word).copied().unwrap_or(0),
        }
    }

    fn command(&self) -> Message {
        let (low, target) = (self.words[COMMAND], self.words[COMMAND_TARGET]);
        let audience = match low >> 18 & 3 {
            0 => Audience::Named { number: (target >> 24) as u8, is_logical: low >> 11 & 1 != 0 },
            1 => Audience::Sender,
            2 => Audience::Everyone,
            _ => Audience::Others,
        };
        Message {
            vector: low as u8,
            kind: kind_of(low >> 8),
            audience,
            is_level: low >> 15 & 1 != 0,
            is_asserted: low >> 14 & 1 != 0,
        }
    }

    pub fn write(&mut self, offset: u64, value: u32, now: u64) -> Effect {
        const IS_SENDING: u32 = 1 << 12;
        const ENTRY: u32 = 0x1_07FF;
        const TIMER_ENTRY: u32 = 0x3_00FF;
        let word = offset as usize >> 4;
        match word {
            ID | LOGICAL_NAME | COMMAND_TARGET => self.words[word] = value & 0xFF00_0000,
            TASK_PRIORITY => self.words[word] = value & 0xFF,
            LOGICAL_FORM => self.words[word] = value | 0x0FFF_FFFF,
            SPURIOUS => {
                self.words[word] = value & 0x3FF;
                if value & TURNED_ON == 0 {
                    self.words[TIMER..=ERROR_ENTRY].iter_mut().for_each(|entry| *entry |= MASKED);
                }
            }
            END => return self.end_service(),
            ERRORS => self.words[word] = 0,
            COMMAND => {
                self.words[word] = value & !IS_SENDING;
                return Effect::Send(self.command());
            }
            TIMER => {
                let was_periodic = self.is_periodic();
                self.words[word] = value & TIMER_ENTRY | if self.is_on() { 0 } else { MASKED };
                if was_periodic != self.is_periodic() && self.next_tick.is_some() {
                    self.start_timer(now);
                }
            }
            0x33..=ERROR_ENTRY => {
                self.words[word] = value & (ENTRY | 0xA000) | if self.is_on() { 0 } else { MASKED };
            }
            START_COUNT => {
                self.words[word] = value;
                self.start_timer(now);
            }
            DIVIDER => {
                let left = u64::from(self.current_count(now));
                self.words[word] = value & 0xB;
                if self.next_tick.is_some() {
                    self.next_tick = Some(now + left * self.divider());
                }
            }
            _ => {}
        }
        Effect::Nothing
    }

    pub fn to_bytes(&self, now: u64) -> [u8; BYTES] {
        let mut bytes = [0; BYTES];
        for (word, place) in bytes.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            place[..4].copy_from_slice(&self.read((word << 4) as u64, now).to_le_bytes());
        }
        bytes
    }

    pub fn load(&mut self, bytes: &[u8; BYTES], now: u64) {
        for (word, place) in self.words.iter_mut().zip(bytes.as_chunks::<16>().0) {
            *word = u32::from_le_bytes([place[0], place[1], place[2], place[3]]);
        }
        self.words[VERSION] = SIX_ENTRIES_OLD_STYLE;
        let left = u64::from(self.words[CURRENT_COUNT]) * self.divider();
        self.start_timer(now);
        if left > 0 && self.next_tick.is_some() {
            self.next_tick = Some(now + left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> LocalApic {
        let mut apic = LocalApic::new(3);
        apic.write(0xF0, 0x1FF, 0);
        apic
    }

    #[test]
    fn the_highest_interrupt_comes_first_and_holds_lower_ones_back() {
        let mut apic = on();
        apic.accept(0x31, false);
        apic.accept(0x52, true);
        assert_eq!(apic.next_interrupt(), Some(0x52));
        apic.start_service(0x52);
        assert_eq!((apic.next_interrupt(), apic.read(0xA0, 0)), (None, 0x50));
        apic.accept(0x61, false);
        assert_eq!(apic.next_interrupt(), Some(0x61));
        apic.start_service(0x61);
        assert_eq!(apic.write(0xB0, 0, 0), Effect::Nothing, "the end of one that came as an edge");
        assert_eq!(apic.write(0xB0, 0, 0), Effect::Ended { vector: 0x52 });
        assert_eq!(apic.next_interrupt(), Some(0x31));
        apic.write(0x80, 0x30, 0);
        assert_eq!(apic.next_interrupt(), None, "the guest works on something as important");
    }

    #[test]
    fn one_that_is_off_takes_only_the_old_controller() {
        let mut apic = LocalApic::new(0);
        apic.accept(0x40, false);
        assert_eq!(apic.next_interrupt(), None);
        assert!(apic.lets_old_controller_through());
        apic.write(0xF0, 0x1FF, 0);
        assert!(!apic.lets_old_controller_through(), "its line is masked");
        apic.write(0x350, 0x700, 0);
        assert!(apic.lets_old_controller_through());
        apic.write(0x360, 0x400, 0);
        assert!(apic.takes_line_1_as_nmi());
    }

    #[test]
    fn the_timer_counts_down_once_or_again_and_again() {
        let mut apic = on();
        apic.write(0x3E0, 0xB, 0);
        apic.write(0x320, 0x40, 0);
        apic.write(0x380, 1000, 100);
        assert_eq!((apic.next_tick(), apic.read(0x390, 600)), (Some(1100), 500));
        assert!(!apic.tick(1099) && apic.tick(1100) && !apic.tick(5000));
        assert_eq!((apic.next_interrupt(), apic.read(0x390, 5000)), (Some(0x40), 0));
        apic.write(0x3E0, 0x3, 0);
        apic.write(0x320, 0x2_0040, 0);
        apic.write(0x380, 10, 0);
        assert_eq!(apic.next_tick(), Some(160), "divided by 16");
        assert!(apic.tick(170) && !apic.tick(170) && apic.tick(500) && apic.tick(500) && !apic.tick(500));
        assert!(apic.tick(10_000_000_000));
        assert_eq!(apic.next_tick(), Some(10_000_000_160), "no flood after a pause");
        apic.write(0x380, 0, 0);
        assert_eq!(apic.next_tick(), None);
    }

    #[test]
    fn messages_find_their_cpus() {
        let mut apic = on();
        apic.write(0xD0, 0x0400_0000, 0);
        let named = |number, is_logical| Audience::Named { number, is_logical };
        assert!(apic.is_meant(named(3, false), false) && !apic.is_meant(named(2, false), false));
        assert!(apic.is_meant(named(0x06, true), false) && !apic.is_meant(named(0x03, true), false));
        assert!(apic.is_meant(named(0xFF, false), false) && apic.is_meant(Audience::Others, false));
        assert!(!apic.is_meant(Audience::Others, true) && apic.is_meant(Audience::Sender, true));
        apic.write(0xE0, 0, 0);
        apic.write(0xD0, 0x2400_0000, 0);
        assert!(apic.is_meant(named(0x26, true), false) && !apic.is_meant(named(0x16, true), false), "in clusters");
        apic.write(0x310, 0x0500_0000, 0);
        let Effect::Send(message) = apic.write(0x300, 0x4611, 0) else { panic!("nothing is sent") };
        let expected = Message {
            vector: 0x11,
            kind: Kind::Startup,
            audience: named(5, false),
            is_level: false,
            is_asserted: true,
        };
        assert_eq!(message, expected);
        let from_device = Message::from_device(0xFEE0_300C, 0x41);
        assert_eq!((from_device.vector, from_device.audience), (0x41, named(3, true)));
    }

    #[test]
    fn it_survives_being_saved() {
        let mut apic = on();
        apic.write(0x320, 0x2_0040, 0);
        apic.write(0x3E0, 0xB, 0);
        apic.write(0x380, 1000, 0);
        apic.accept(0x77, true);
        let mut other = LocalApic::new(0);
        other.load(&apic.to_bytes(400), 9000);
        assert_eq!((other.number(), other.next_interrupt(), other.next_tick()), (3, Some(0x77), Some(9600)));
    }
}
