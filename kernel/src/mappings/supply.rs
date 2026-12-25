use super::*;
use crate::lock::Lock;
use crate::memory::frames::Frame;
use crate::memory::{tables, window};
use crate::task::Task;
use crate::wait::{Waiters, wait};

/// One program at a time can supply the pages of its own mappings, and one page is asked for at a time.
struct Supply {
    owner: Option<Process>,
    wanted: Option<u64>,
    suppliers: Waiters,
    faulting: Waiters,
}

// SAFETY: a process is a place in a static table.
unsafe impl Send for Supply {}

static SUPPLY: Lock<Supply> =
    Lock::new(Supply { owner: None, wanted: None, suppliers: Waiters::new(), faulting: Waiters::new() });

impl Supply {
    fn stop(&mut self) {
        (self.owner, self.wanted) = (None, None);
        self.suppliers.wake();
        self.faulting.wake();
    }
}

pub fn forget(task: *mut Task) {
    let mut supply = SUPPLY.lock();
    supply.suppliers.forget(task);
    supply.faulting.forget(task);
}

pub fn end(process: Process) {
    let mut supply = SUPPLY.lock();
    if supply.owner == Some(process) {
        supply.stop();
    }
}

pub fn watch(process: Process, start: u64, len: u64) -> Option<()> {
    let end = start.checked_add(len).filter(|&end| end > start)?;
    let mut space = space(process);
    let watched = space.ranges.within_mut(&(start..end));
    if watched.is_empty() {
        return None;
    }
    watched.iter_mut().for_each(|mapping| mapping.is_watched = true);
    let mut supply = SUPPLY.lock();
    supply.stop();
    supply.owner = Some(process);
    Some(())
}

pub fn next_wanted() -> Option<u64> {
    wait(&SUPPLY, |supply| {
        supply.suppliers.leave();
        if supply.owner.is_none() || supply.wanted.is_some() {
            return Some(supply.wanted);
        }
        supply.suppliers.join();
        None
    })
}

/// `data` is the program's memory, which is read before anything is locked.
pub fn supply(address: u64, data: &[u8]) -> Option<()> {
    let frame = Frame::zeroed()?;
    let len = data.len().min(PAGE as usize);
    // SAFETY: nobody else knows the frame yet, and it has room for a page.
    unsafe { window::<u8>(frame.address()).copy_from_nonoverlapping(data.as_ptr(), len) };
    let owner = SUPPLY.lock().owner?;
    let _space = space(owner);
    let page = page_of(address);
    if SUPPLY.lock().wanted != Some(page) {
        return None;
    }
    tables::map(root_of(owner), page, frame.address(), page_flags(READ | WRITE))?;
    frame.into_address();
    let mut supply = SUPPLY.lock();
    supply.wanted = None;
    supply.faulting.wake();
    Some(())
}

pub fn is_supplied_by_itself(process: Process) -> bool {
    SUPPLY.lock().owner == Some(process)
}

pub fn ask_for(page: u64) {
    wait(&SUPPLY, |supply| {
        supply.faulting.leave();
        if supply.owner.is_some() && supply.wanted.is_some() {
            supply.faulting.join();
            return None;
        }
        supply.wanted = supply.owner.map(|_| page);
        supply.suppliers.wake();
        Some(())
    });
    wait(&SUPPLY, |supply| {
        supply.faulting.leave();
        if supply.wanted != Some(page) {
            return Some(());
        }
        supply.faulting.join();
        None
    });
}
