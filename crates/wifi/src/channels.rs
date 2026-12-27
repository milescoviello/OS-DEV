use alloc::vec::Vec;

use crate::half;
use crate::modes::Width;

const IN_STORAGE: [u8; 39] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 36, 40, 44, 48, 52, 56, 60, 64, 100, 104, 108, 112, 116, 120, 124,
    128, 132, 136, 140, 144, 149, 153, 157, 161, 165,
];
const LAST_OF_2_GHZ: u8 = 14;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Channel {
    pub number: u8,
    /// Whoever sends first here may disturb a radar or break the law of a country.
    pub is_quiet: bool,
    pub widest: Width,
}

impl Channel {
    pub fn is_2_ghz(self) -> bool {
        self.number <= LAST_OF_2_GHZ
    }
}

pub fn allowed(software_section: &[u8]) -> Vec<Channel> {
    const SKU: usize = 2 * 2;
    const HAS_5_GHZ: u16 = 1 << 1;
    const FLAGS: usize = 0x20 * 2;
    const IS_ALLOWED: u16 = 1 << 0;
    const MAY_SEND_FIRST: u16 = 1 << 3;
    const MAY_HAVE_40_MHZ: u16 = 1 << 9;
    const MAY_HAVE_80_MHZ: u16 = 1 << 10;
    let has_5_ghz = software_section.get(SKU..).and_then(half).is_some_and(|sku| sku & HAS_5_GHZ != 0);
    let flags =
        software_section.get(FLAGS..).unwrap_or_default().as_chunks().0.iter().map(|flags| u16::from_le_bytes(*flags));
    let channels = IN_STORAGE.into_iter().zip(flags).filter(|(_, flags)| flags & IS_ALLOWED != 0);
    channels
        .map(|(number, flags)| Channel {
            number,
            is_quiet: flags & MAY_SEND_FIRST == 0,
            widest: match () {
                () if flags & MAY_HAVE_80_MHZ != 0 => Width::Mhz80,
                () if flags & MAY_HAVE_40_MHZ != 0 => Width::Mhz40,
                () => Width::Mhz20,
            },
        })
        .filter(|channel| channel.is_2_ghz() || has_5_ghz)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_storage_says_which_channels_are_allowed() {
        let mut section = std::vec![0; 0x40 + 39 * 2];
        section[4] = 1;
        (section[0x40], section[0x42], section[0x40 + 14 * 2]) = (0b1001, 0b0001, 0b1001);
        section[0x40 + 14 * 2 + 1] = 0b110;
        let quiet = |number, is_quiet| Channel { number, is_quiet, widest: Width::Mhz20 };
        let wide = Channel { widest: Width::Mhz80, ..quiet(36, false) };
        assert_eq!(allowed(&section), [quiet(1, false), quiet(2, true)]);
        section[4] = 3;
        assert_eq!(allowed(&section), [quiet(1, false), quiet(2, true), wide]);
        assert_eq!(allowed(&section[..0x43]), [quiet(1, false)]);
        assert_eq!(allowed(&[]), []);
    }
}
