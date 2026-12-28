use alloc::vec::Vec;
use core::cell::Cell;

use intel::places::Places;
use intel::tables::{DIRECTORY_ENTRIES, ENTRIES, SPACE, directory_base, directory_entry, entry};

use super::Card;
use crate::memory::frames::Frame;
use crate::memory::{PAGE, window};

const TABLE_BYTES: u64 = ENTRIES as u64 * PAGE;

/// What a program has not put there leads to a page of its own, because the engine stops for good at an address without
/// one.
pub struct Space {
    card: &'static Card,
    first_entry: u32,
    tables: Vec<Option<Frame>>,
    nowhere: Frame,
    empty_table: Frame,
    places: Places,
    has_new_tables: Cell<bool>,
}

fn fill(table: &Frame, value: u32) {
    // SAFETY: the frame belongs to the caller, and it has room for that many entries.
    unsafe { core::slice::from_raw_parts_mut(window::<u32>(table.address()), ENTRIES) }.fill(value);
}

impl Space {
    pub fn new(card: &'static Card) -> Option<Self> {
        const NEVER_USED: u64 = 64 * PAGE;
        let (nowhere, empty_table) = (Frame::zeroed()?, Frame::zeroed()?);
        fill(&empty_table, entry(nowhere.address()));
        let mut tables = Vec::new();
        tables.try_reserve_exact(DIRECTORY_ENTRIES).ok()?;
        tables.resize_with(DIRECTORY_ENTRIES, || None);
        let first_entry = card.take_entries(DIRECTORY_ENTRIES as u64)?;
        (0..DIRECTORY_ENTRIES as u32)
            .for_each(|index| card.write_entry(first_entry + index, directory_entry(empty_table.address())));
        card.flush_entries();
        let places = Places::new(NEVER_USED..SPACE);
        Some(Self { card, first_entry, tables, nowhere, empty_table, places, has_new_tables: Cell::new(false) })
    }

    pub fn base(&self) -> u32 {
        directory_base(self.first_entry)
    }

    /// The engine keeps the directory, so it has to load it again to see another table.
    pub fn take_news(&self) -> bool {
        self.has_new_tables.replace(false)
    }

    fn table(&mut self, index: usize) -> Option<&Frame> {
        if self.tables[index].is_none() {
            let table = Frame::new()?;
            fill(&table, entry(self.nowhere.address()));
            self.card.write_entry(self.first_entry + index as u32, directory_entry(table.address()));
            self.card.flush_entries();
            self.tables[index] = Some(table);
            self.has_new_tables.set(true);
        }
        self.tables[index].as_ref()
    }

    fn write(&mut self, address: u64, value: u32) -> Option<()> {
        let table = self.table((address / TABLE_BYTES) as usize)?;
        let place = window::<u32>(table.address()).wrapping_add((address / PAGE) as usize % ENTRIES);
        // SAFETY: the table belongs to this space, and the engine reads an entry as a whole.
        unsafe { place.write_volatile(value) };
        Some(())
    }

    pub fn map(&mut self, pages: &[Frame], align: u64) -> Option<u64> {
        let start = self.places.take(pages.len() as u64 * PAGE, align.max(PAGE))?;
        let addresses = (start..).step_by(PAGE as usize);
        let is_mapped = addresses.zip(pages).try_for_each(|(at, page)| self.write(at, entry(page.address())));
        if is_mapped.is_none() {
            self.unmap(start, pages.len());
            return None;
        }
        Some(start)
    }

    pub fn unmap(&mut self, start: u64, pages: usize) {
        let nowhere = entry(self.nowhere.address());
        for address in (start..).step_by(PAGE as usize).take(pages) {
            if self.tables[(address / TABLE_BYTES) as usize].is_some() {
                _ = self.write(address, nowhere);
            }
        }
        self.places.give_back(start);
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        (0..DIRECTORY_ENTRIES as u32).for_each(|index| self.card.write_entry(self.first_entry + index, 0));
        self.card.flush_entries();
        self.card.give_back_entries(self.first_entry);
        debug_assert!(self.empty_table.address() != 0);
    }
}
