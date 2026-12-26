pub const IS_LEGACY_SUPPORT: u8 = 1;
pub const BY_FIRMWARE: u32 = 1 << 16;
pub const BY_SYSTEM: u32 = 1 << 24;

pub fn without_firmware_interrupts(control: u32) -> u32 {
    const RESERVED: u32 = 0x7 << 1 | 0xFF << 5 | 0x7 << 17;
    const WAITING: u32 = 0x7 << 29;
    control & RESERVED | WAITING
}

pub fn capabilities(features: u32, read: impl Fn(usize) -> Option<u32>) -> impl Iterator<Item = (usize, u32)> {
    const MOST: usize = 64;
    const WORD: usize = 4;
    let first = (features >> 16) as usize * WORD;
    let mut next = Some(first).filter(|&at| at != 0);
    core::iter::from_fn(move || {
        let at = next?;
        let value = read(at)?;
        let step = (value >> 8 & 0xFF) as usize * WORD;
        next = (step != 0).then_some(at + step);
        Some((at, value))
    })
    .take(MOST)
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    fn list(words: &[(usize, u32)], features: u32) -> Vec<(usize, u32)> {
        capabilities(features, |at| words.iter().find(|word| word.0 == at).map(|word| word.1)).collect()
    }

    #[test]
    fn each_capability_says_how_far_the_next_one_is() {
        let words = [(0x8000, 0x0000_0402), (0x8010, 0x0001_0801), (0x8030, 0x0000_000A)];
        assert_eq!(list(&words, 0x2000 << 16 | 0x5), words);
    }

    #[test]
    fn a_list_ends_outside_the_registers_or_after_many() {
        assert_eq!(list(&[], 0x2000 << 16), []);
        assert_eq!(list(&[(0x20, 0x01)], 0), []);
        assert_eq!(capabilities(8 << 16, |_| Some(0x0102)).count(), 64);
    }

    #[test]
    fn only_the_interrupts_of_the_firmware_go_off() {
        assert_eq!(without_firmware_interrupts(0xFFFF_FFFF), 0xE00E_1FEE);
        assert_eq!(without_firmware_interrupts(0x0000_2011), 0xE000_0000);
    }
}
