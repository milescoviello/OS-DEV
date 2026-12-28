pub const PAGE: u64 = 4096;
pub const ENTRIES: usize = 1024;
/// A page of the directory covers 4 MiB, and all of them the 2 GiB that a context can use.
pub const DIRECTORY_ENTRIES: usize = 512;
pub const SPACE: u64 = 2 << 30;

const IS_VALID: u32 = 1;
/// Kept in the cache that the CPU uses too, so neither side has to write anything back.
const IN_SHARED_CACHE: u32 = 2 << 1;

/// The entries have 32 bits, and the address up to 39: what does not fit goes where the page offset would be.
fn address(frame: u64) -> u32 {
    debug_assert!(frame.is_multiple_of(PAGE) && frame < 1 << 39);
    frame as u32 | (frame >> 28) as u32 & 0x7F0
}

pub fn entry(frame: u64) -> u32 {
    address(frame) | IN_SHARED_CACHE | IS_VALID
}

pub fn directory_entry(table: u64) -> u32 {
    address(table) | IS_VALID
}

/// The directory of a context takes the place of `DIRECTORY_ENTRIES` entries in the global table.
pub fn directory_base(first_entry: u32) -> u32 {
    const LINE: u32 = 64;
    (first_entry * size_of::<u32>() as u32 / LINE) << 16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_hold_addresses_above_4_gib() {
        assert_eq!(entry(0x1234_5000), 0x1234_5005);
        assert_eq!(entry(0x3_1234_5000), 0x1234_5035);
        assert_eq!(directory_entry(0x4F_FFFF_F000), 0xFFFF_F4F1);
        assert_eq!(directory_base(0x4_0000), 0x4000_0000);
    }
}
