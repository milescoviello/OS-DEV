use super::{Error, Result};
use crate::{Sector, u16_at, u32_at};

const ENTRIES_HAVE_KINDS: u32 = 0x2;
const JOURNAL_HAS_CHANGES: u32 = 0x4;
const EXTENTS: u32 = 0x40;
const LARGE_DESCRIPTORS: u32 = 0x80;
const GROUPS_SHARE_METADATA: u32 = 0x200;
const SEED_OF_SUMS: u32 = 0x2000;
const KNOWN_TO_READ: u32 =
    ENTRIES_HAVE_KINDS | JOURNAL_HAS_CHANGES | EXTENTS | LARGE_DESCRIPTORS | GROUPS_SHARE_METADATA | SEED_OF_SUMS;

const FEWER_SUPERBLOCKS: u32 = 0x1;
pub(super) const LARGE_FILES: u32 = 0x2;
const HUGE_FILES: u32 = 0x8;
const MANY_DIRECTORIES: u32 = 0x20;
const LARGER_INODES: u32 = 0x40;
const KNOWN_TO_WRITE: u32 = FEWER_SUPERBLOCKS | LARGE_FILES | HUGE_FILES | MANY_DIRECTORIES | LARGER_INODES;

const DESCRIPTOR: usize = 32;

pub(super) struct Features {
    pub(super) can_change: bool,
    pub(super) has_extents: bool,
    pub(super) entries_have_kinds: bool,
    has_large_descriptors: bool,
}

impl Default for Features {
    fn default() -> Self {
        Self { can_change: true, has_extents: false, entries_have_kinds: false, has_large_descriptors: false }
    }
}

impl Features {
    pub(super) fn parse(superblock: &Sector) -> Result<Self> {
        let (needed, needed_to_write) = (u32_at(superblock, 96), u32_at(superblock, 100));
        if needed & !KNOWN_TO_READ != 0 {
            return Err(Error::Unsupported);
        }
        Ok(Self {
            can_change: needed_to_write & !KNOWN_TO_WRITE == 0 && needed & JOURNAL_HAS_CHANGES == 0,
            has_extents: needed & EXTENTS != 0,
            entries_have_kinds: needed & ENTRIES_HAVE_KINDS != 0,
            has_large_descriptors: needed & LARGE_DESCRIPTORS != 0,
        })
    }

    pub(super) fn descriptor_size(&self, superblock: &Sector) -> usize {
        if self.has_large_descriptors { u16_at(superblock, 254).into() } else { DESCRIPTOR }
    }
}
