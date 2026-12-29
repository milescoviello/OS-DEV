use core::sync::atomic::{AtomicU64, Ordering::*};

use super::frames::{self, Frame};
use super::tables::{
    ACCESSED, ADDRESS, COPY_ON_WRITE, DIRTY, ENTRIES, HUGE, HUGE_PAGE, NO_EXECUTE, PRESENT, SWAPPED, Table, USER,
    UserPage, WRITABLE, forget_all, map, map_window, pages_below, root, split_everything_in, store, table,
    user_page_in,
};
use super::{PAGE, swap, window};

#[derive(Clone, Copy, Debug, Default)]
pub struct WorkingSet {
    pub resident: u64,
    pub referenced: u64,
    pub dirty: u64,
    pub writable: u64,
}

const USER_HALF: usize = ENTRIES / 2;

static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);

fn kernel_root() -> &'static Table {
    table(KERNEL_ROOT.load(Relaxed))
}

fn below(entry: &AtomicU64) -> Option<u64> {
    let value = entry.load(Acquire);
    (value & (PRESENT | HUGE) == PRESENT).then_some(value & ADDRESS)
}

fn children(owner: &'static Table) -> impl Iterator<Item = (u64, u64)> {
    owner.iter().enumerate().filter_map(|(at, entry)| Some((at as u64, below(entry)?)))
}

fn user_tables(root: u64) -> impl Iterator<Item = (u64, u64)> {
    children(table(root)).take_while(|(at, _)| *at < USER_HALF as u64)
}

fn user_directories(root: u64) -> impl Iterator<Item = (u64, u64)> {
    user_tables(root).flat_map(|(top, tables)| {
        children(table(tables)).map(move |(middle, directory)| (top << 39 | middle << 30, directory))
    })
}

fn user_page_tables(root: u64) -> impl Iterator<Item = (u64, u64)> {
    user_directories(root).flat_map(|(start, directory)| {
        children(table(directory)).map(move |(at, pages)| (start + at * HUGE_PAGE, pages))
    })
}

fn user_entries(root: u64) -> impl Iterator<Item = (u64, &'static AtomicU64)> {
    user_page_tables(root).flat_map(|(start, pages)| (start..).step_by(PAGE as usize).zip(table(pages)))
}

fn user_pages(root: u64) -> impl Iterator<Item = &'static AtomicU64> {
    let huge = user_directories(root).flat_map(|(_, directory)| table(directory).iter().filter(|entry| is_huge(entry)));
    let is_user = |entry: &&AtomicU64| entry.load(Relaxed) & (PRESENT | USER) == PRESENT | USER;
    user_entries(root).map(|(_, entry)| entry).chain(huge).filter(is_user)
}

fn is_huge(entry: &AtomicU64) -> bool {
    entry.load(Relaxed) & (PRESENT | HUGE) == PRESENT | HUGE
}

fn swap_slot(entry: u64) -> Option<usize> {
    (entry & (PRESENT | SWAPPED) == SWAPPED).then_some((entry / PAGE) as usize)
}

pub fn swapped(slot: usize) -> u64 {
    (slot as u64 * PAGE) | SWAPPED
}

pub fn create() -> Option<u64> {
    let space = Frame::zeroed()?;
    for (entry, shared) in table(space.address()).iter().zip(kernel_root()).skip(USER_HALF) {
        entry.store(shared.load(Relaxed), Relaxed);
    }
    Some(space.into_address())
}

pub fn destroy(space: u64) {
    if space == 0 || space == KERNEL_ROOT.load(Relaxed) || space == root() {
        return;
    }
    for (_, tables) in user_tables(space) {
        for (_, directory) in children(table(tables)) {
            for entry in table(directory) {
                let value = entry.load(Relaxed);
                match (value & PRESENT != 0, value & HUGE != 0) {
                    (false, _) => {}
                    (true, true) => frames::release_huge(value & ADDRESS & !(HUGE_PAGE - 1)),
                    (true, false) => {
                        let pages = || table(value & ADDRESS).iter().map(|entry| entry.load(Relaxed));
                        let present = pages().filter(|page| page & PRESENT != 0);
                        frames::release_each(present.map(|page| page & ADDRESS));
                        pages().filter_map(swap_slot).for_each(swap::release);
                        frames::release(value & ADDRESS);
                    }
                }
            }
            frames::release(directory);
        }
        frames::release(tables);
    }
    frames::release(space);
}

fn copy_page(child: u64, address: u64, value: u64) -> Option<()> {
    let copy = Frame::new()?;
    // SAFETY: the parent's page is mapped in the window, and nobody else knows about the copy.
    unsafe { window::<u8>(copy.address()).copy_from_nonoverlapping(window(value & ADDRESS), PAGE as usize) };
    map(child, address, copy.address(), value & (WRITABLE | USER | NO_EXECUTE))?;
    copy.into_address();
    Some(())
}

/// The CPU sets the accessed and dirty bits while this runs, so the entry changes only if it is still what was read.
fn make_read_only(entry: &AtomicU64) -> u64 {
    entry.update(AcqRel, Acquire, |value| if value & WRITABLE != 0 { value & !WRITABLE | COPY_ON_WRITE } else { value })
}

fn is_shared_by_a_fork(value: u64) -> bool {
    value & (PRESENT | USER) == PRESENT | USER && frames::is_counted(value & ADDRESS)
}

/// One lock for a whole table: the parent can have hundreds of thousands of pages.
fn share_table(child: u64, start: u64, pages: &'static Table) -> Option<()> {
    let values = || pages.iter().map(|entry| entry.load(Acquire));
    if values().all(|value| value == 0) {
        return Some(());
    }
    let own = pages_below(child, start)?;
    frames::share_each(values().filter(|&value| is_shared_by_a_fork(value)).map(|value| value & ADDRESS));
    for (entry, own) in pages.iter().zip(own).filter(|(entry, _)| is_shared_by_a_fork(entry.load(Relaxed))) {
        let value = make_read_only(entry);
        let copy = if value & (WRITABLE | COPY_ON_WRITE) != 0 { COPY_ON_WRITE } else { 0 };
        own.store(value & (ADDRESS | USER | NO_EXECUTE) | PRESENT | copy, Release);
    }
    let rest = (start..).step_by(PAGE as usize).zip(values()).filter(|&(_, value)| !is_shared_by_a_fork(value));
    rest.into_iter().try_for_each(|(address, value)| match swap_slot(value) {
        Some(slot) => {
            let copy = swap::duplicate(slot)?;
            let is_stored = store(child, address, swapped(copy));
            if is_stored.is_none() {
                swap::release(copy);
            }
            is_stored
        }
        None if value & (PRESENT | USER) == PRESENT | USER => copy_page(child, address, value),
        None => Some(()),
    })
}

/// The running program's pages become its child's too.
pub fn fork(child: u64) -> Option<()> {
    user_directories(root()).try_for_each(|(_, directory)| split_everything_in(directory))?;
    let is_shared = user_page_tables(root()).try_for_each(|(start, pages)| share_table(child, start, table(pages)));
    forget_all();
    is_shared
}

pub fn user_byte(space: u64, address: u64) -> Option<u8> {
    let UserPage::Mapped(entry) = user_page_in(space & ADDRESS, address) else { return None };
    let size = if entry & HUGE != 0 { HUGE_PAGE } else { PAGE };
    let physical = entry & ADDRESS & !(size - 1) | (address % size);
    // SAFETY: the window maps all of physical memory. The program can change the byte at any time.
    Some(unsafe { window::<u8>(physical).read_volatile() })
}

pub fn clear_accessed(space: u64) {
    for entry in user_pages(space & ADDRESS) {
        entry.fetch_and(!ACCESSED, Relaxed);
    }
    if space & ADDRESS == root() {
        forget_all();
    }
}

pub fn working_set(space: u64) -> WorkingSet {
    let mut pages = WorkingSet { resident: 0, referenced: 0, dirty: 0, writable: 0 };
    for entry in user_pages(space & ADDRESS) {
        let value = entry.load(Relaxed);
        let count = |bit| if value & bit != 0 { if is_huge(entry) { ENTRIES as u64 } else { 1 } } else { 0 };
        pages.resident += count(PRESENT);
        pages.referenced += count(ACCESSED);
        pages.dirty += count(DIRTY);
        pages.writable += count(WRITABLE);
    }
    pages
}

pub fn start() {
    KERNEL_ROOT.store(root(), Relaxed);
    map_window();
}
