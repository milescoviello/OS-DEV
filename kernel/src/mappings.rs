mod change;
pub mod fault;
mod fill;
pub mod heap;
pub mod image;
pub mod layout;
mod listing;
mod map;
mod memories;
pub mod programs;
mod ranges;
pub mod report;
mod supply;
#[cfg(test)]
mod tests;
mod unmap;
mod write_back;

use core::ops::Range;
use core::sync::atomic::AtomicU32;

use crate::lock::{TaskGuard, TaskLock};
use crate::log;
use crate::memory::tables::{ADDRESS, HUGE_PAGE, NO_EXECUTE, USER, WRITABLE};
use crate::memory::{PAGE, flush, frames};
use crate::processes::limits::{self, Limit};
use crate::processes::{MOST as MOST_PROCESSES, Process};
use ranges::{Content, Mapping, Ranges, Refused};
pub use ranges::{EXECUTE, READ, WRITE};

pub use fault::{bring_in, handle as handle_fault, is_behind_a_file, read_other, write_other};
pub use listing::{print_maps, print_pages, print_usage};
pub use map::{Sharing, map_graphics, map_memory_file, map_named, map_zeros};
pub use memories::{Memory, Visit};
pub use report::{describe, place_of};
pub use supply::{forget, supply};

const AREA: Range<u64> = 0x1_0000_0000..0x2000_0000_0000;

/// The program's memory may not be touched while this is locked: the page fault that brings a page in locks it too.
struct Space {
    ranges: Ranges,
    first_choice: u64,
    locks_new: bool,
    pages_filled: AtomicU32,
}

impl Space {
    #[expect(clippy::declare_interior_mutable_const, reason = "only the start value")]
    const EMPTY: Self =
        Self { ranges: Ranges::new(), first_choice: AREA.start, locks_new: false, pages_filled: AtomicU32::new(0) };
}

pub fn has_mapping(process: Process, address: u64) -> bool {
    space(process).ranges.find(address).is_some()
}

pub fn is_code(process: Process, address: u64) -> bool {
    space(process).ranges.find(address).is_some_and(|mapping| mapping.access & EXECUTE != 0)
}

pub fn is_shared(process: Process, address: u64) -> bool {
    space(process).ranges.find(address).is_some_and(|mapping| mapping.is_shared)
}

pub fn count(process: Process) -> usize {
    space(process).ranges.all().len()
}

/// The process can change to another memory while this waits for the lock.
fn space(process: Process) -> TaskGuard<'static, Space> {
    static OF_NOBODY: TaskLock<Space> = TaskLock::new(Space::EMPTY);
    loop {
        let memory = process.memory();
        let space = memory.map_or(&OF_NOBODY, Memory::space).lock();
        if process.memory() == memory {
            return space;
        }
    }
}

/// One lock per step, because whoever goes through the mappings may write to the program's memory in between.
fn each(process: Process) -> impl Iterator<Item = Mapping> {
    let mut at = 0;
    core::iter::from_fn(move || {
        let next = space(process).ranges.within(&(at..u64::MAX)).first()?.clone();
        at = next.end;
        Some(next)
    })
}

pub fn bytes(process: Process) -> u64 {
    each(process).map(|mapping| mapping.end - mapping.start).sum()
}

fn root_of(process: Process) -> u64 {
    process.root() & ADDRESS
}

fn page_of(address: u64) -> u64 {
    address & !(PAGE - 1)
}

fn whole_pages(len: u64) -> Option<u64> {
    len.checked_next_multiple_of(PAGE).filter(|&len| len > 0)
}

fn pages_around(start: u64, len: u64) -> Option<Range<u64>> {
    let end = start.checked_add(len)?.checked_next_multiple_of(PAGE)?;
    (len > 0).then(|| page_of(start)..end)
}

fn page_flags(access: u8) -> u64 {
    let flag = |is_set, flag| if is_set { flag } else { 0 };
    flag(access != 0, USER) | flag(access & WRITE != 0, WRITABLE) | flag(access & EXECUTE == 0, NO_EXECUTE)
}

pub fn for_each_range(process: Process, mut show: impl FnMut(Range<u64>)) {
    space(process).ranges.all().iter().for_each(|mapping| show(mapping.start..mapping.end));
}

/// With one thread nobody else uses these pages. Otherwise a frame may only be given to someone else once no CPU
/// remembers it.
fn others_forget(process: Process) -> bool {
    let is_alone = !process.has_more_threads() && !process.memory().is_some_and(Memory::is_shared);
    is_alone || flush::others_forget_pages_of(process.root())
}

/// Frames that are no longer mapped, but that other CPUs may still remember.
struct Leaving {
    process: Process,
    pages: [u64; Self::ROOM],
    len: usize,
    huge: Option<u64>,
}

impl Leaving {
    const ROOM: usize = 128;

    fn new(process: Process) -> Self {
        Self { process, pages: [0; Self::ROOM], len: 0, huge: None }
    }

    fn add(&mut self, frame: u64) {
        self.pages[self.len] = frame;
        self.len += 1;
        if self.len == Self::ROOM {
            self.release();
        }
    }

    fn add_huge(&mut self, frame: u64) {
        self.huge = Some(frame);
        self.release();
    }

    fn release(&mut self) {
        let (count, huge) = (core::mem::take(&mut self.len), self.huge.take());
        if count == 0 && huge.is_none() {
            return;
        }
        if !others_forget(self.process) {
            log!("[vmm] {count} pages of a program are kept: another CPU may still use them");
            return;
        }
        self.pages[..count].iter().for_each(|&frame| frames::release(frame));
        if let Some(frame) = huge {
            frames::release_huge(frame);
        }
    }
}

impl Drop for Leaving {
    fn drop(&mut self) {
        self.release();
    }
}
