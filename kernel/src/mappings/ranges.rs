use crate::files::open_path::OpenPath;
use crate::files::shared_pages::{Running, SharedPages};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ops::Range;

use crate::memory::PAGE;
use crate::memory_files::Shared;

const MOST: usize = 65_530;

pub const READ: u8 = 1;
pub const WRITE: u8 = 2;
pub const EXECUTE: u8 = 4;

#[derive(Clone)]
pub enum Content {
    Zeros,
    HugeZeros,
    /// Behind the `filled` bytes come zeros, because a program's image can ask for more memory than its file has.
    File {
        path: Arc<OpenPath>,
        offset: u64,
        filled: Option<u64>,
        pages: Option<Arc<SharedPages>>,
        _runs: Option<Running>,
    },
    MemoryFile {
        file: Shared,
        offset: u64,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AtFork {
    Copied,
    Empty,
    Missing,
}

#[derive(Clone)]
pub struct Mapping {
    pub start: u64,
    pub end: u64,
    pub content: Content,
    pub access: u8,
    pub is_shared: bool,
    pub may_be_written: bool,
    pub is_sealed: bool,
    pub is_locked: bool,
    pub has_only_small_pages: bool,
    /// Another thread supplies its pages.
    pub is_watched: bool,
    pub at_fork: AtFork,
}

/// In order of their addresses, and no two of them ever have an address in common.
pub struct Ranges(Vec<Mapping>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

impl Content {
    fn skip(&mut self, bytes: u64) {
        match self {
            Self::Zeros | Self::HugeZeros => {}
            Self::File { offset, filled, .. } => {
                *offset += bytes;
                *filled = filled.map(|filled| filled.saturating_sub(bytes));
            }
            Self::MemoryFile { offset, .. } => *offset += bytes,
        }
    }

    fn continues_as(&self, next: &Self, after: u64) -> bool {
        match (self, next) {
            (Self::Zeros, Self::Zeros) => true,
            (
                Self::File { path, offset, filled: None, .. },
                Self::File { path: next_path, offset: next_offset, filled: None, .. },
            ) => Arc::ptr_eq(path, next_path) && offset + after == *next_offset,
            (Self::MemoryFile { file, offset }, Self::MemoryFile { file: next_file, offset: next_offset }) => {
                file == next_file && offset + after == *next_offset
            }
            _ => false,
        }
    }
}

impl Mapping {
    pub fn new(range: Range<u64>, content: Content, access: u8) -> Self {
        Self {
            start: range.start,
            end: range.end,
            content,
            access,
            is_shared: false,
            may_be_written: true,
            is_sealed: false,
            is_locked: false,
            has_only_small_pages: false,
            is_watched: false,
            at_fork: AtFork::Copied,
        }
    }

    pub fn len(&self) -> u64 {
        self.end - self.start
    }

    pub fn is_huge(&self) -> bool {
        matches!(self.content, Content::HugeZeros)
    }

    pub fn allows(&self, access: u8) -> bool {
        self.access & access == access
    }

    fn split_off(&mut self, at: u64) -> Self {
        let mut rest = self.clone();
        rest.content.skip(at - self.start);
        rest.start = at;
        self.end = at;
        rest
    }

    fn continues_as(&self, next: &Self) -> bool {
        let rules = |mapping: &Self| {
            (
                mapping.access,
                (mapping.is_shared, mapping.may_be_written),
                mapping.is_sealed,
                mapping.is_locked,
                mapping.has_only_small_pages,
                (mapping.is_watched, mapping.at_fork),
            )
        };
        self.end == next.start && rules(self) == rules(next) && self.content.continues_as(&next.content, self.len())
    }
}

impl Ranges {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    fn first_ending_after(&self, address: u64) -> usize {
        self.0.partition_point(|mapping| mapping.end <= address)
    }

    pub fn all(&self) -> &[Mapping] {
        &self.0
    }

    pub fn find(&self, address: u64) -> Option<&Mapping> {
        self.0.get(self.first_ending_after(address)).filter(|mapping| mapping.start <= address)
    }

    fn places_within(&self, range: &Range<u64>) -> Range<usize> {
        let first = self.first_ending_after(range.start);
        first..first.max(self.0.partition_point(|mapping| mapping.start < range.end))
    }

    pub fn within(&self, range: &Range<u64>) -> &[Mapping] {
        &self.0[self.places_within(range)]
    }

    pub fn within_mut(&mut self, range: &Range<u64>) -> &mut [Mapping] {
        let places = self.places_within(range);
        &mut self.0[places]
    }

    pub fn is_covered(&self, range: &Range<u64>) -> bool {
        let mut at = range.start;
        for mapping in self.within(range) {
            if mapping.start > at {
                return false;
            }
            at = mapping.end;
        }
        at >= range.end
    }

    pub fn total(&self) -> u64 {
        self.0.iter().map(Mapping::len).sum()
    }

    fn has_room_for(&mut self, more: usize) -> Result<(), Refused> {
        let fits = self.0.len() + more <= MOST && self.0.try_reserve(more).is_ok();
        if fits { Ok(()) } else { Err(Refused) }
    }

    pub fn insert(&mut self, new: Mapping) -> Result<(), Refused> {
        let place = self.places_within(&(new.start..new.end));
        if new.start >= new.end || !place.is_empty() {
            return Err(Refused);
        }
        self.has_room_for(1)?;
        self.0.insert(place.start, new);
        Ok(())
    }

    /// One page stays free in front of each new range, so that a program that runs over the end of the one before
    /// faults.
    pub fn find_gap(&self, within: Range<u64>, len: u64, align: u64) -> Option<u64> {
        let align_up = |address: u64| Some(address.checked_add(align - 1)? & !(align - 1));
        let mut start = align_up(within.start)?;
        for mapping in &self.0[self.first_ending_after(start)..] {
            if start.checked_add(len)? <= mapping.start {
                break;
            }
            start = align_up(mapping.end.checked_add(PAGE)?)?;
        }
        (start.checked_add(len)? <= within.end).then_some(start)
    }

    fn split_at(&mut self, at: u64) {
        let place = self.first_ending_after(at);
        if let Some(mapping) = self.0.get_mut(place)
            && mapping.start < at
        {
            let rest = mapping.split_off(at);
            self.0.insert(place + 1, rest);
        }
    }

    /// Afterwards no mapping crosses either end of the range.
    pub fn split_around(&mut self, range: &Range<u64>) -> Result<(), Refused> {
        self.has_room_for(2)?;
        self.split_at(range.start);
        self.split_at(range.end);
        Ok(())
    }

    /// `split_around` comes first, so that this cannot fail half way.
    pub fn remove(&mut self, range: &Range<u64>) {
        let places = self.places_within(range);
        self.0.drain(places);
    }

    /// Programs that change the access of single pages back and forth would fill the table with pieces.
    pub fn join_around(&mut self, range: &Range<u64>) {
        let Range { start, end } = self.places_within(range);
        for place in (start.max(1)..(end + 1).min(self.0.len())).rev() {
            if self.0[place - 1].continues_as(&self.0[place]) {
                self.0[place - 1].end = self.0[place].end;
                self.0.remove(place);
            }
        }
    }

    pub fn grow(&mut self, start: u64, new_end: u64) -> Result<(), Refused> {
        let place = self.first_ending_after(start);
        let is_free = self.0.get(place + 1).is_none_or(|next| next.start >= new_end);
        match self.0.get_mut(place) {
            Some(mapping) if mapping.start == start && is_free => {
                mapping.end = new_end;
                Ok(())
            }
            _ => Err(Refused),
        }
    }

    pub fn copy(&self) -> Result<Self, Refused> {
        let mut copy = Self::new();
        copy.has_room_for(self.0.len())?;
        copy.0.extend(self.0.iter().cloned());
        Ok(copy)
    }

    pub fn change_all(&mut self, change: impl FnMut(&mut Mapping)) {
        self.0.iter_mut().for_each(change);
    }
}
