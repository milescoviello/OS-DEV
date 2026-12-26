use core::sync::atomic::{AtomicU64, Ordering::*};

use super::frames::{self, Frame};
use super::tables::{
    ACCESSED, ADDRESS, COPY_ON_WRITE, DIRTY, ENTRIES, HUGE, HUGE_PAGE, NO_EXECUTE, PRESENT, SWAPPED, Table, USER,
    WRITABLE, forget_all, map, map_window, root, store, table, translate,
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

/// Every address space holds the kernel's own tables too, and those stay when a program ends.
fn own_tables(root: u64) -> impl Iterator<Item = (u64, u64)> {
    let of_program = children(table(root)).take_while(|(at, _)| *at < USER_HALF as u64);
    of_program.filter(|(at, tables)| below(&kernel_root()[*at as usize]) != Some(*tables))
}

fn own_directories(at: u64, tables: u64) -> impl Iterator<Item = (u64, u64)> {
    let kernel = below(&kernel_root()[at as usize]).map(table);
    children(table(tables))
        .filter(move |(at, directory)| kernel.is_none_or(|kernel| below(&kernel[*at as usize]) != Some(*directory)))
}

fn user_entries(root: u64) -> impl Iterator<Item = (u64, &'static AtomicU64)> {
    let directories = own_tables(root).flat_map(|(top, tables)| {
        own_directories(top, tables).map(move |(middle, directory)| (top << 39 | middle << 30, directory))
    });
    let pages = directories.flat_map(|(start, directory)| {
        children(table(directory)).map(move |(at, pages)| (start + at * HUGE_PAGE, pages))
    });
    pages.flat_map(|(start, pages)| (start..).step_by(PAGE as usize).zip(table(pages)))
}

fn user_pages(root: u64) -> impl Iterator<Item = (u64, &'static AtomicU64)> {
    user_entries(root).filter(|(_, entry)| entry.load(Relaxed) & (PRESENT | USER) == PRESENT | USER)
}

fn swap_slot(entry: u64) -> Option<usize> {
    (entry & (PRESENT | SWAPPED) == SWAPPED).then_some((entry / PAGE) as usize)
}

pub fn swapped(slot: usize) -> u64 {
    (slot as u64 * PAGE) | SWAPPED
}

pub fn create() -> Option<u64> {
    let (space, tables) = (Frame::zeroed()?, Frame::zeroed()?);
    let kernel = kernel_root();
    for (entry, shared) in table(space.address()).iter().zip(kernel).skip(USER_HALF) {
        entry.store(shared.load(Relaxed), Relaxed);
    }
    for (entry, shared) in table(tables.address()).iter().zip(table(below(&kernel[0])?)).skip(1) {
        entry.store(shared.load(Relaxed), Relaxed);
    }
    table(space.address())[0].store(tables.into_address() | PRESENT | WRITABLE | USER, Release);
    Some(space.into_address())
}

pub fn destroy(space: u64) {
    if space == 0 || space == KERNEL_ROOT.load(Relaxed) || space == root() {
        return;
    }
    for (top, tables) in own_tables(space) {
        for (_, directory) in own_directories(top, tables) {
            for entry in table(directory) {
                let value = entry.load(Relaxed);
                match (value & PRESENT != 0, value & HUGE != 0) {
                    (false, _) => {}
                    (true, true) => frames::release_run(value & ADDRESS & !(HUGE_PAGE - 1), ENTRIES as u64),
                    (true, false) => {
                        for page in table(value & ADDRESS).iter().map(|entry| entry.load(Relaxed)) {
                            if page & PRESENT != 0 {
                                frames::release(page & ADDRESS);
                            } else if let Some(slot) = swap_slot(page) {
                                swap::release(slot);
                            }
                        }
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
fn share_page(child: u64, address: u64, entry: &AtomicU64) -> Option<()> {
    let mut value = entry.load(Acquire);
    loop {
        if value & (PRESENT | USER) != PRESENT | USER {
            return Some(());
        }
        let frame = value & ADDRESS;
        if !frames::is_counted(frame) {
            return copy_page(child, address, value);
        }
        frames::share(frame);
        if value & WRITABLE != 0 {
            let read_only = value & !WRITABLE | COPY_ON_WRITE;
            if let Err(changed) = entry.compare_exchange(value, read_only, AcqRel, Acquire) {
                frames::release(frame);
                value = changed;
                continue;
            }
        }
        let shared = if value & (WRITABLE | COPY_ON_WRITE) != 0 { COPY_ON_WRITE } else { 0 };
        let is_mapped = map(child, address, frame, value & (USER | NO_EXECUTE) | shared);
        if is_mapped.is_none() {
            frames::release(frame);
        }
        return is_mapped;
    }
}

/// The running program's pages become its child's too.
pub fn fork(child: u64) -> Option<()> {
    let is_shared = user_entries(root()).try_for_each(|(address, entry)| match swap_slot(entry.load(Acquire)) {
        Some(slot) => {
            let copy = swap::duplicate(slot)?;
            let is_stored = store(child, address, swapped(copy));
            if is_stored.is_none() {
                swap::release(copy);
            }
            is_stored
        }
        None => share_page(child, address, entry),
    });
    forget_all();
    is_shared
}

/// Only programs of this system live there. What is not mapped has no byte.
pub fn user_byte(space: u64, address: u64) -> Option<u8> {
    const PROGRAMS: core::ops::Range<u64> = 0x4000_0000..0x8000_1000;
    let physical = PROGRAMS.contains(&address).then(|| translate(space & ADDRESS, address))??;
    // SAFETY: the window maps all of physical memory. The program can change the byte at any time.
    Some(unsafe { window::<u8>(physical).read_volatile() })
}

pub fn clear_accessed(space: u64) {
    for (_, entry) in user_pages(space & ADDRESS) {
        entry.fetch_and(!ACCESSED, Relaxed);
    }
    if space & ADDRESS == root() {
        forget_all();
    }
}

pub fn working_set(space: u64) -> WorkingSet {
    let mut pages = WorkingSet { resident: 0, referenced: 0, dirty: 0, writable: 0 };
    for (_, entry) in user_pages(space & ADDRESS) {
        let value = entry.load(Relaxed);
        pages.resident += 1;
        pages.referenced += u64::from(value & ACCESSED != 0);
        pages.dirty += u64::from(value & DIRTY != 0);
        pages.writable += u64::from(value & WRITABLE != 0);
    }
    pages
}

pub fn start() {
    KERNEL_ROOT.store(root(), Relaxed);
    map_window();
}
