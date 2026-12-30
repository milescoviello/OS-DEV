use core::arch::asm;
use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};

use super::frames::{self, Frame};
use super::{PAGE, PHYSICAL_MEMORY, window};
use crate::lock::Lock;

pub const PRESENT: u64 = 1 << 0;
pub const WRITABLE: u64 = 1 << 1;
pub const USER: u64 = 1 << 2;
/// `cpu::allow_combined_writes` gives this bit its meaning.
pub const COMBINES_WRITES: u64 = 1 << 3;
pub const UNCACHED: u64 = 1 << 4;
pub const ACCESSED: u64 = 1 << 5;
pub const DIRTY: u64 = 1 << 6;
pub const HUGE: u64 = 1 << 7;
pub const SWAPPED: u64 = 1 << 9;
pub const COPY_ON_WRITE: u64 = 1 << 10;
pub const NO_EXECUTE: u64 = 1 << 63;
pub const ADDRESS: u64 = 0x000F_FFFF_FFFF_F000;

pub const ENTRIES: usize = 512;
pub const HUGE_PAGE: u64 = PAGE * ENTRIES as u64;
const HUGE_OFFSET: u64 = HUGE_PAGE - 1;
const DIRECTORY: u32 = 21;

pub type Table = [AtomicU64; ENTRIES];

static CHANGES: Lock<()> = Lock::new(());
static WINDOW_IS_MAPPED: AtomicBool = AtomicBool::new(false);

pub fn table(address: u64) -> &'static Table {
    let start = if WINDOW_IS_MAPPED.load(Relaxed) {
        window(address)
    } else {
        core::ptr::with_exposed_provenance_mut(address as usize)
    };
    // SAFETY: `address` is a page table's frame, which is mapped, and every access to it is atomic.
    unsafe { &*start }
}

pub fn root() -> u64 {
    let root: u64;
    // SAFETY: only reads the register.
    unsafe { asm!("mov {}, cr3", out(reg) root, options(nomem, nostack, preserves_flags)) };
    root & ADDRESS
}

pub fn forget_all() {
    // SAFETY: loading the same tables again only drops what the CPU remembers of them.
    #[cfg(not(test))]
    unsafe {
        asm!("mov cr3, {}", in(reg) root(), options(nostack, preserves_flags))
    };
}

pub fn forget(address: u64) {
    // SAFETY: only drops what the CPU remembers of one page.
    unsafe { asm!("invlpg [{}]", in(reg) address, options(nostack, preserves_flags)) };
}

fn index(address: u64, shift: u32) -> usize {
    (address >> shift) as usize % ENTRIES
}

enum Place {
    Page(&'static AtomicU64),
    Huge(&'static AtomicU64),
}

fn find(root: u64, address: u64) -> Option<Place> {
    let mut level = table(root);
    for shift in [39, 30, DIRECTORY] {
        let entry = &level[index(address, shift)];
        let value = entry.load(Acquire);
        if value & PRESENT == 0 {
            return None;
        }
        if value & HUGE != 0 {
            return (shift == DIRECTORY).then_some(Place::Huge(entry));
        }
        level = table(value & ADDRESS);
    }
    Some(Place::Page(&level[index(address, 12)]))
}

fn find_page(root: u64, address: u64) -> Option<&'static AtomicU64> {
    match find(root, address)? {
        Place::Page(entry) => Some(entry),
        Place::Huge(_) => None,
    }
}

pub fn translate(root: u64, address: u64) -> Option<u64> {
    match find(root, address)? {
        Place::Huge(entry) => Some(entry.load(Relaxed) & ADDRESS & !HUGE_OFFSET | address & HUGE_OFFSET),
        Place::Page(entry) => {
            let value = entry.load(Relaxed);
            (value & PRESENT != 0).then_some(value & ADDRESS | (address % PAGE))
        }
    }
}

fn split(entry: &AtomicU64, address: u64) -> Option<()> {
    let value = entry.load(Relaxed);
    let start = value & ADDRESS & !HUGE_OFFSET;
    let flags = PRESENT | value & (WRITABLE | USER | COMBINES_WRITES | UNCACHED | NO_EXECUTE);
    let pages = Frame::new()?;
    for (page, entry) in (start..).step_by(PAGE as usize).zip(table(pages.address())) {
        entry.store(page | flags, Relaxed);
    }
    entry.store(pages.into_address() | PRESENT | WRITABLE | value & USER, Release);
    // One address is enough for all of a huge page, even if the CPU remembers it in parts.
    forget(address);
    Some(())
}

/// A change up to an address may not reach into the huge page that goes on behind it.
pub fn split_at(root: u64, address: u64) -> Option<()> {
    let _changes = CHANGES.lock();
    match find(root, address) {
        Some(Place::Huge(entry)) if !address.is_multiple_of(HUGE_PAGE) => split(entry, address),
        _ => Some(()),
    }
}

pub fn split_everything_in(directory: u64) -> Option<()> {
    let _changes = CHANGES.lock();
    let huge = table(directory).iter().filter(|entry| entry.load(Relaxed) & (PRESENT | HUGE) == PRESENT | HUGE);
    huge.into_iter().try_for_each(|entry| split(entry, 0))
}

/// The table of pages that were all given back stays there, empty.
pub fn has_pages(root: u64, address: u64) -> bool {
    let mut level = table(root);
    for shift in [39, 30, DIRECTORY] {
        let value = level[index(address, shift)].load(Acquire);
        if value & PRESENT == 0 {
            return false;
        }
        if value & HUGE != 0 {
            return true;
        }
        level = table(value & ADDRESS);
    }
    level.iter().any(|entry| entry.load(Relaxed) != 0)
}

fn table_below(entry: &AtomicU64, flags: u64) -> Option<&'static Table> {
    if entry.load(Acquire) & PRESENT == 0 {
        let below = Frame::new()?.into_address();
        table(below).iter().for_each(|entry| entry.store(0, Relaxed));
        entry.store(below | PRESENT | WRITABLE | flags & USER, Release);
    } else if flags & USER != 0 {
        entry.fetch_or(USER, Relaxed);
    }
    Some(table(entry.load(Relaxed) & ADDRESS))
}

fn directory(root: u64, address: u64, flags: u64) -> Option<&'static AtomicU64> {
    let tables = table_below(&table(root)[index(address, 39)], flags)?;
    Some(&table_below(&tables[index(address, 30)], flags)?[index(address, DIRECTORY)])
}

pub fn share_from_now_on(root: u64, addresses: &Range<u64>) -> Option<()> {
    const COVERED: usize = 1 << 39;
    let _changes = CHANGES.lock();
    let mut entries = addresses.clone().step_by(COVERED).map(|address| &table(root)[index(address, 39)]);
    entries.try_for_each(|entry| table_below(entry, 0).map(drop))
}

pub fn map(root: u64, address: u64, frame: u64, flags: u64) -> Option<()> {
    let _changes = CHANGES.lock();
    let entry = directory(root, address, flags)?;
    if entry.load(Relaxed) & (PRESENT | HUGE) == PRESENT | HUGE {
        split(entry, address)?;
    }
    let page = &table_below(entry, flags)?[index(address, 12)];
    let before = page.swap(frame & ADDRESS | PRESENT | flags, AcqRel);
    if before & PRESENT != 0 {
        forget(address);
    }
    Some(())
}

/// The empty table that was there can still be in use by the walk of another CPU, so the caller gives it back.
pub fn map_huge(root: u64, address: u64, frame: u64, flags: u64) -> Option<Option<Frame>> {
    let _changes = CHANGES.lock();
    let entry = directory(root, address, flags)?;
    let before = entry.swap(frame & !HUGE_OFFSET | PRESENT | HUGE | flags, AcqRel);
    forget(address);
    Some((before & (PRESENT | HUGE) == PRESENT).then(|| Frame::from_address(before & ADDRESS)))
}

pub fn take_pages(range: &mut Range<u64>, taken: &mut [u64]) -> usize {
    let _changes = CHANGES.lock();
    let mut count = 0;
    let mut pages = pages(root(), range.clone());
    while count < taken.len()
        && let Some((address, entry)) = pages.next()
    {
        taken[count] = entry.swap(0, AcqRel) & ADDRESS;
        forget(address);
        range.start = address + PAGE;
        count += 1;
    }
    count
}

pub fn unmap(address: u64) {
    let _changes = CHANGES.lock();
    if let Some(entry) = find_page(root(), address) {
        entry.store(0, Release);
        forget(address);
    }
}

/// A page that others have too stays read-only until the fault that copies it, whatever the new flags say.
pub fn protect_entry(address: u64, entry: &AtomicU64, flags: u64) -> Option<()> {
    let _changes = CHANGES.lock();
    let value = entry.load(Relaxed);
    if value & PRESENT == 0 {
        return None;
    }
    // A fork splits huge pages first, so nobody else has one of them.
    let is_new_writer = flags & WRITABLE != 0 && value & (WRITABLE | HUGE) == 0;
    let copy = if is_new_writer && frames::has_others(value & ADDRESS) { COPY_ON_WRITE } else { value & COPY_ON_WRITE };
    let flags = if copy != 0 { flags & !WRITABLE } else { flags };
    entry.store(value & (ADDRESS | DIRTY | ACCESSED | HUGE) | copy | PRESENT | flags, Release);
    forget(address);
    Some(())
}

pub fn protect(address: u64, flags: u64) -> Option<()> {
    protect_entry(address, find_page(root(), address)?, flags)
}

pub fn pages_below(root: u64, address: u64) -> Option<&'static Table> {
    let _changes = CHANGES.lock();
    table_below(directory(root, address, USER)?, USER)
}

/// `value` is a whole entry, which need not be present.
pub fn store(root: u64, address: u64, value: u64) -> Option<()> {
    let _changes = CHANGES.lock();
    let entry = directory(root, address, value)?;
    table_below(entry, value)?[index(address, 12)].store(value, Release);
    Some(())
}

/// Returns the table that the huge page takes the place of. Its pages are still in use until every CPU forgot them.
pub fn replace_table(root: u64, address: u64, run: u64, flags: u64) -> Option<u64> {
    let _changes = CHANGES.lock();
    let entry = directory(root, address, flags)?;
    let before = entry.load(Relaxed);
    if before & (PRESENT | HUGE) != PRESENT {
        return None;
    }
    entry.store(run | PRESENT | HUGE | flags, Release);
    (address..address + HUGE_PAGE).step_by(PAGE as usize).for_each(forget);
    Some(before & ADDRESS)
}

pub fn release_with_pages(pages: u64) {
    let present = table(pages).iter().map(|entry| entry.load(Relaxed)).filter(|value| value & PRESENT != 0);
    present.for_each(|value| frames::release(value & ADDRESS));
    frames::release(pages);
}

/// Skips whole tables that are not there: engines map gigabytes and use little of them.
pub fn pages(root: u64, range: Range<u64>) -> impl Iterator<Item = (u64, &'static AtomicU64)> {
    let mut at = range.start;
    core::iter::from_fn(move || {
        'next: while at < range.end {
            let address = at;
            let mut level = table(root);
            for shift in [39, 30, DIRECTORY] {
                let entry = &level[index(address, shift)];
                let value = entry.load(Acquire);
                if value & PRESENT == 0 {
                    at = ((address >> shift) + 1) << shift;
                    continue 'next;
                }
                if value & HUGE != 0 {
                    at = ((address >> shift) + 1) << shift;
                    return Some((address & !HUGE_OFFSET, entry));
                }
                level = table(value & ADDRESS);
            }
            at = address + PAGE;
            let entry = &level[index(address, 12)];
            if entry.load(Relaxed) != 0 {
                return Some((address, entry));
            }
        }
        None
    })
}

pub fn split_huge(address: u64) {
    if let Some(Place::Huge(entry)) = find(root(), address) {
        split(entry, address);
    }
}

pub fn entry(address: u64) -> u64 {
    entry_in(root(), address)
}

pub fn entry_in(root: u64, address: u64) -> u64 {
    find_page(root, address).map_or(0, |entry| entry.load(Relaxed))
}

pub enum UserPage {
    Missing,
    Forbidden,
    Mapped(u64),
}

pub fn user_page(address: u64) -> UserPage {
    user_page_in(root(), address)
}

pub fn user_page_in(root: u64, address: u64) -> UserPage {
    let mut level = table(root);
    for shift in [39, 30, DIRECTORY, 12] {
        let value = level[index(address, shift)].load(Acquire);
        if value & PRESENT == 0 {
            return UserPage::Missing;
        }
        if value & USER == 0 {
            return UserPage::Forbidden;
        }
        if shift == 12 || value & HUGE != 0 {
            return UserPage::Mapped(value);
        }
        level = table(value & ADDRESS);
    }
    UserPage::Missing
}

pub fn map_window() {
    let end = frames::bytes_spanned();
    for start in (0..end).step_by(HUGE_PAGE as usize) {
        map_huge(root(), PHYSICAL_MEMORY + start, start, WRITABLE);
    }
    WINDOW_IS_MAPPED.store(true, Relaxed);
}
