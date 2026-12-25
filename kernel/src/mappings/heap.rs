use super::unmap::drop_pages;
use super::*;
use crate::bindings::app_oom_kill;
use crate::memory::frames::Frame;
use crate::memory::tables;

pub const HEAP: Range<u64> = 0x4800_0000..0x5000_0000;

pub fn end(process: Process) -> u64 {
    process.get(|program| program.heap_end).max(HEAP.start)
}

fn add_page(process: Process, page: u64) -> Option<()> {
    let frame = Frame::zeroed()?;
    tables::map(root_of(process), page, frame.address(), page_flags(READ | WRITE))?;
    frame.into_address();
    Some(())
}

/// Returns where the new memory starts.
pub fn grow(process: Process, more: i64) -> Option<u64> {
    let locked = space(process);
    let old = end(process);
    let Some(more) = u64::try_from(more).ok().and_then(whole_pages) else { return Some(old) };
    let new = old.checked_add(more).filter(|&new| new <= HEAP.end)?;
    let limit = process.get(|program| program.rlim_data);
    (limit == 0 || new - HEAP.start <= limit).then_some(())?;
    if (old..new).step_by(PAGE as usize).try_for_each(|page| add_page(process, page)).is_none() {
        drop_pages(process, old..new);
        drop(locked);
        log!("[app] pid {} asked for {more} more bytes, and no memory is free", process.id());
        // SAFETY: ends a program that uses much memory, and nothing is locked here.
        unsafe { app_oom_kill() };
        return None;
    }
    process.set(|program| program.heap_end = new);
    Some(old)
}

pub fn shrink(process: Process, new_end: u64) {
    let _locked = space(process);
    let Some(new) = new_end.max(HEAP.start).checked_next_multiple_of(PAGE) else { return };
    let old = end(process);
    if new < old {
        process.set(|program| program.heap_end = new);
        drop_pages(process, new..old);
    }
}
