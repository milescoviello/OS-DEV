const PRESENT: u64 = 1 << 0;
const WRITABLE: u64 = 1 << 1;
const USER: u64 = 1 << 2;
const ACCESSED: u64 = 1 << 5;
const DIRTY: u64 = 1 << 6;
const LARGE: u64 = 1 << 7;
const NO_EXECUTE: u64 = 1 << 63;

const PAGING: u64 = 1 << 31;
const WRITE_PROTECT: u64 = 1 << 16;
const LARGE_PAGES: u64 = 1 << 4;
const LONG_ENTRIES: u64 = 1 << 5;
const LONG_MODE_ACTIVE: u64 = 1 << 10;
const NO_EXECUTE_ENABLED: u64 = 1 << 11;

#[derive(Clone, Copy, Debug, Default)]
pub struct Access {
    pub is_write: bool,
    pub is_user: bool,
    pub is_fetch: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    PageFault(u32),
    NoSuchMemory,
}

pub trait Tables {
    fn entry(&mut self, place: u64, bytes: usize) -> Option<u64>;
    fn set_entry(&mut self, place: u64, bytes: usize, value: u64) -> Option<()>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Paging {
    pub cr0: u64,
    pub cr3: u64,
    pub cr4: u64,
    pub efer: u64,
}

struct Shape {
    root: u64,
    levels: u32,
    entry_bytes: usize,
    index_bits: u32,
    most_large_level: u32,
}

impl Paging {
    fn shape(&self) -> Shape {
        const PAGE_TABLE: u64 = 0x000F_FFFF_FFFF_F000;
        const POINTERS: u64 = 0xFFFF_FFE0;
        let (long, extended) = (self.efer & LONG_MODE_ACTIVE != 0, self.cr4 & LONG_ENTRIES != 0);
        match (long, extended) {
            (true, _) => {
                Shape { root: self.cr3 & PAGE_TABLE, levels: 4, entry_bytes: 8, index_bits: 9, most_large_level: 3 }
            }
            (false, true) => {
                Shape { root: self.cr3 & POINTERS, levels: 3, entry_bytes: 8, index_bits: 9, most_large_level: 2 }
            }
            (false, false) => {
                let most_large_level = if self.cr4 & LARGE_PAGES != 0 { 2 } else { 1 };
                Shape { root: self.cr3 & 0xFFFF_F000, levels: 2, entry_bytes: 4, index_bits: 10, most_large_level }
            }
        }
    }

    fn error(&self, access: Access, is_present: bool) -> Refused {
        let sees_fetches = self.efer & NO_EXECUTE_ENABLED != 0;
        let bits = [is_present, access.is_write, access.is_user, false, access.is_fetch && sees_fetches];
        Refused::PageFault(bits.iter().enumerate().map(|(bit, &is_set)| u32::from(is_set) << bit).sum())
    }

    fn is_allowed(&self, rights: u64, no_execute: u64, access: Access) -> bool {
        let write_is_right = rights & WRITABLE != 0 || !access.is_user && self.cr0 & WRITE_PROTECT == 0;
        (!access.is_user || rights & USER != 0)
            && (!access.is_write || write_is_right)
            && !(access.is_fetch && self.efer & NO_EXECUTE_ENABLED != 0 && no_execute != 0)
    }

    pub fn translate(&self, tables: &mut impl Tables, address: u64, access: Access) -> Result<u64, Refused> {
        if self.cr0 & PAGING == 0 {
            return Ok(address);
        }
        let Shape { mut root, levels, entry_bytes, index_bits, most_large_level } = self.shape();
        let (mut rights, mut no_execute) = (WRITABLE | USER, 0);
        for level in (1..=levels).rev() {
            let shift = 12 + index_bits * (level - 1);
            let index = address >> shift & ((1 << index_bits) - 1);
            let place = root + index * entry_bytes as u64;
            let entry = tables.entry(place, entry_bytes).ok_or(Refused::NoSuchMemory)?;
            if entry & PRESENT == 0 {
                return Err(self.error(access, false));
            }
            // The four entries at the top of the three-level form have no rights.
            let is_pointer = levels == 3 && level == 3;
            if !is_pointer {
                rights &= entry;
                no_execute |= if entry_bytes == 8 { entry & NO_EXECUTE } else { 0 };
            }
            let is_last = level == 1 || level <= most_large_level && entry & LARGE != 0;
            if is_last && !self.is_allowed(rights, no_execute, access) {
                return Err(self.error(access, true));
            }
            let used = if is_pointer { 0 } else { ACCESSED } | if is_last && access.is_write { DIRTY } else { 0 };
            if entry & used != used {
                tables.set_entry(place, entry_bytes, entry | used).ok_or(Refused::NoSuchMemory)?;
            }
            if is_last {
                return Ok(start_of_page(entry, entry_bytes, shift) | address & ((1 << shift) - 1));
            }
            root = entry & if entry_bytes == 8 { 0x000F_FFFF_FFFF_F000 } else { 0xFFFF_F000 };
        }
        Err(Refused::NoSuchMemory)
    }
}

fn start_of_page(entry: u64, entry_bytes: usize, shift: u32) -> u64 {
    if entry_bytes == 4 && shift > 12 {
        // The bits of a 4 MB page's address above 4 GB lie in the middle of the entry.
        return entry & 0xFFC0_0000 | (entry >> 13 & 0xFF) << 32;
    }
    entry & 0x000F_FFFF_FFFF_F000 & !((1 << shift) - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct Memory(BTreeMap<u64, u64>);

    impl Tables for Memory {
        fn entry(&mut self, place: u64, _: usize) -> Option<u64> {
            Some(self.0.get(&place).copied().unwrap_or(0))
        }

        fn set_entry(&mut self, place: u64, _: usize, value: u64) -> Option<()> {
            self.0.insert(place, value);
            Some(())
        }
    }

    const READ: Access = Access { is_write: false, is_user: false, is_fetch: false };
    const WRITE: Access = Access { is_write: true, ..READ };
    const LONG: Paging = Paging {
        cr0: PAGING | WRITE_PROTECT,
        cr3: 0x1000,
        cr4: LONG_ENTRIES,
        efer: LONG_MODE_ACTIVE | NO_EXECUTE_ENABLED,
    };

    #[test]
    fn without_paging_an_address_is_its_own() {
        assert_eq!(Paging::default().translate(&mut Memory(BTreeMap::new()), 0x1234_5678, WRITE), Ok(0x1234_5678));
    }

    #[test]
    fn four_levels_lead_to_a_page_and_are_marked_as_used() {
        let address = 0xFFFF_8000_0040_3ABC_u64;
        let mut memory = Memory(BTreeMap::from([
            (0x1000 + 256 * 8, 0x2000 | 7),
            (0x2000, 0x3000 | 7),
            (0x3000 + 2 * 8, 0x4000 | 7),
            (0x4000 + 3 * 8, 0x9000 | PRESENT | NO_EXECUTE),
        ]));
        assert_eq!(LONG.translate(&mut memory, address, READ), Ok(0x9ABC));
        assert_eq!(memory.0[&0x4018], 0x9000 | PRESENT | ACCESSED | NO_EXECUTE);
        assert_eq!(memory.0[&0x2000], 0x3000 | 7 | ACCESSED);
        assert_eq!(LONG.translate(&mut memory, address, WRITE), Err(Refused::PageFault(3)));
        assert_eq!(LONG.translate(&mut memory, address, Access { is_user: true, ..READ }), Err(Refused::PageFault(5)));
        assert_eq!(
            LONG.translate(&mut memory, address, Access { is_fetch: true, ..READ }),
            Err(Refused::PageFault(17))
        );
        let unprotected = Paging { cr0: PAGING, ..LONG };
        assert_eq!(unprotected.translate(&mut memory, address, WRITE), Ok(0x9ABC));
        assert_eq!(memory.0[&0x4018] & DIRTY, DIRTY);
        assert_eq!(LONG.translate(&mut memory, address + 0x1000, WRITE), Err(Refused::PageFault(2)));
    }

    #[test]
    fn large_pages_end_the_walk_early() {
        let mut memory = Memory(BTreeMap::from([
            (0x1000, 0x2000 | 7),
            (0x2000, 0x3000 | 7),
            (0x2008, 0x8000_0000 | LARGE | 3),
            (0x3008, 0x60_0000 | LARGE | 3),
        ]));
        assert_eq!(LONG.translate(&mut memory, 0x2A_BCDE, WRITE), Ok(0x6A_BCDE));
        assert_eq!(LONG.translate(&mut memory, 0x4ABC_DEF0, READ), Ok(0x8ABC_DEF0));
    }

    #[test]
    fn older_forms_have_fewer_levels() {
        let old = Paging { cr0: PAGING, cr3: 0x1000, cr4: LARGE_PAGES, efer: 0 };
        let mut memory = Memory(BTreeMap::from([
            (0x1000 + 4, 0x40_0000 | LARGE | 3),
            (0x1000 + 8, 0x3000 | 3),
            (0x3004, 0x7000 | 3),
        ]));
        assert_eq!(old.translate(&mut memory, 0x51_2345, WRITE), Ok(0x51_2345));
        assert_eq!(old.translate(&mut memory, 0x80_1123, WRITE), Ok(0x7123));
        let extended = Paging { cr3: 0x5020, cr4: LONG_ENTRIES, ..old };
        let mut memory =
            Memory(BTreeMap::from([(0x5020, 0x6000 | PRESENT), (0x6008, 0x20_0000 | LARGE | 3), (0x6010, 0)]));
        assert_eq!(extended.translate(&mut memory, 0x30_1111, WRITE), Ok(0x30_1111));
        assert_eq!(memory.0[&0x5020], 0x6000 | PRESENT, "an entry at the top has no such bit");
        assert_eq!(extended.translate(&mut memory, 0x40_0000, WRITE), Err(Refused::PageFault(2)));
    }
}
