use crate::messages::{Audience, Kind, Message, kind_of};

pub const PINS: usize = 24;
pub const ADDRESS: u64 = 0xFEC0_0000;
pub const BYTES: usize = 216;

const MASKED: u64 = 1 << 16;
const IS_LEVEL: u64 = 1 << 15;
const IS_SERVED: u64 = 1 << 14;
const IS_WAITING: u64 = 1 << 12;
const IS_LOGICAL: u64 = 1 << 11;

#[derive(Clone, Debug)]
pub struct IoApic {
    selected: u32,
    number: u32,
    lines: u32,
    entries: [u64; PINS],
}

impl Default for IoApic {
    fn default() -> Self {
        Self::new()
    }
}

impl IoApic {
    pub const fn new() -> Self {
        Self { selected: 0, number: 0, lines: 0, entries: [MASKED; PINS] }
    }

    fn message(&mut self, pin: usize) -> Option<Message> {
        let entry = self.entries[pin];
        let is_level = entry & IS_LEVEL != 0;
        if entry & MASKED != 0 || is_level && entry & IS_SERVED != 0 {
            return None;
        }
        let kind = kind_of((entry >> 8) as u32);
        if is_level && matches!(kind, Kind::Fixed | Kind::LowestPriority) {
            self.entries[pin] |= IS_SERVED;
        }
        let audience = Audience::Named { number: (entry >> 56) as u8, is_logical: entry & IS_LOGICAL != 0 };
        Some(Message { vector: entry as u8, kind, audience, is_level, is_asserted: true })
    }

    pub fn set_line(&mut self, pin: usize, is_high: bool) -> Option<Message> {
        let bit = 1_u32.checked_shl(pin as u32).filter(|_| pin < PINS)?;
        let was_high = self.lines & bit != 0;
        if !is_high {
            self.lines &= !bit;
            return None;
        }
        self.lines |= bit;
        if was_high && self.entries[pin] & IS_LEVEL == 0 { None } else { self.message(pin) }
    }

    pub fn end(&mut self, vector: u8) -> impl Iterator<Item = Message> {
        (0..PINS).filter_map(move |pin| {
            let entry = self.entries[pin];
            if entry as u8 != vector || entry & (IS_LEVEL | IS_SERVED) != IS_LEVEL | IS_SERVED {
                return None;
            }
            self.entries[pin] &= !IS_SERVED;
            if self.lines >> pin & 1 != 0 { self.message(pin) } else { None }
        })
    }

    pub fn read(&self, offset: u64) -> u32 {
        const LAST_PIN_AND_VERSION: u32 = (PINS as u32 - 1) << 16 | 0x11;
        match (offset, self.selected) {
            (0x00, _) => self.selected,
            (0x10, 0 | 2) => self.number << 24,
            (0x10, 1) => LAST_PIN_AND_VERSION,
            (0x10, selected @ 0x10..) => {
                let word = selected as usize - 0x10;
                self.entries.get(word / 2).map_or(0, |entry| (entry >> (32 * (word % 2))) as u32)
            }
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u64, value: u32) -> Option<Message> {
        const READ_ONLY: u64 = IS_SERVED | IS_WAITING;
        match (offset, self.selected) {
            (0x00, _) => self.selected = value & 0xFF,
            (0x10, 0) => self.number = value >> 24 & 0xF,
            (0x10, selected @ 0x10..) => {
                let word = selected as usize - 0x10;
                let pin = word / 2;
                let entry = self.entries.get_mut(pin)?;
                let shift = 32 * (word % 2);
                let new = *entry & !(0xFFFF_FFFF << shift) | u64::from(value) << shift;
                *entry = new & !READ_ONLY & 0xFF00_0000_0001_FFFF | *entry & READ_ONLY;
                if *entry & IS_LEVEL == 0 {
                    *entry &= !IS_SERVED;
                }
                if *entry & IS_LEVEL != 0 && self.lines >> pin & 1 != 0 {
                    return self.message(pin);
                }
            }
            _ => {}
        }
        None
    }

    pub fn to_bytes(&self) -> [u8; BYTES] {
        let mut bytes = [0; BYTES];
        bytes[..8].copy_from_slice(&ADDRESS.to_le_bytes());
        for (place, word) in bytes[8..20].as_chunks_mut().0.iter_mut().zip([self.selected, self.number, self.lines]) {
            *place = u32::to_le_bytes(word);
        }
        for (place, entry) in bytes[24..].as_chunks_mut().0.iter_mut().zip(self.entries) {
            *place = u64::to_le_bytes(entry);
        }
        bytes
    }

    pub fn load(&mut self, bytes: &[u8; BYTES]) {
        let word = |at: usize| u32::from_le_bytes(core::array::from_fn(|byte| bytes[at + byte]));
        (self.selected, self.number, self.lines) = (word(8), word(12), word(16));
        for (entry, place) in self.entries.iter_mut().zip(bytes[24..].as_chunks().0) {
            *entry = u64::from_le_bytes(*place);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_entry(apic: &mut IoApic, pin: u32, entry: u64) -> Option<Message> {
        apic.write(0, 0x11 + 2 * pin);
        apic.write(0x10, (entry >> 32) as u32);
        apic.write(0, 0x10 + 2 * pin);
        apic.write(0x10, entry as u32)
    }

    #[test]
    fn an_edge_sends_one_message() {
        let mut apic = IoApic::new();
        assert_eq!(apic.set_line(4, true), None, "it is masked");
        apic.set_line(4, false);
        set_entry(&mut apic, 4, 0x0200_0000_0000_0041);
        let message = apic.set_line(4, true).unwrap();
        assert_eq!((message.vector, message.is_level), (0x41, false));
        assert_eq!(message.audience, Audience::Named { number: 2, is_logical: false });
        assert_eq!(apic.set_line(4, true), None);
        apic.set_line(4, false);
        assert!(apic.set_line(4, true).is_some());
    }

    #[test]
    fn a_level_comes_again_until_the_line_is_low() {
        let mut apic = IoApic::new();
        apic.set_line(10, true);
        assert!(set_entry(&mut apic, 10, IS_LEVEL | 0x55).is_some(), "it is high already");
        assert_eq!(apic.set_line(10, true), None, "still being served");
        assert_eq!(apic.read(0x10) >> 14 & 1, 1);
        assert_eq!(apic.end(0x54).count(), 0);
        assert_eq!(apic.end(0x55).count(), 1);
        apic.set_line(10, false);
        assert_eq!(apic.end(0x55).count(), 0);
        assert_eq!(apic.read(0x10) >> 14 & 1, 0);
        assert!(apic.set_line(10, true).is_some());
    }

    #[test]
    fn it_survives_being_saved_and_tells_its_size() {
        let mut apic = IoApic::new();
        set_entry(&mut apic, 3, 0x33);
        apic.write(0, 1);
        assert_eq!(apic.read(0x10), 0x17_0011);
        let mut other = IoApic::new();
        other.load(&apic.to_bytes());
        assert_eq!((other.entries, other.selected), (apic.entries, 1));
        assert_eq!(apic.set_line(99, true), None);
    }
}
