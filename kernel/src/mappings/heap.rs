use super::layout::Layout;
use super::unmap::drop_pages;
use super::*;
use crate::memory::frames::Frame;
use crate::memory::tables;
use crate::processes::memory_use;

pub const HEAP: Range<u64> = 0x4800_0000..0x5000_0000;

pub fn range(process: Process) -> Range<u64> {
    let start = if process.is_linux() { process.heap_start() } else { HEAP.start };
    start..process.heap_end().max(start)
}

fn end(process: Process) -> u64 {
    range(process).end
}

pub fn size(process: Process) -> u64 {
    let range = range(process);
    range.end - range.start
}

pub fn move_end(process: Process, wanted: u64) -> u64 {
    let mut space = space(process);
    let Range { start, end } = range(process);
    let (Some(old), Some(new)) = (end.checked_next_multiple_of(PAGE), wanted.checked_next_multiple_of(PAGE)) else {
        return end;
    };
    let is_done = if wanted < start || wanted - start > limits::get(process, Limit::Data) {
        false
    } else if new > old {
        let more = old..new;
        let is_free = Layout::of(process).allows(&more) && space.ranges.within(&more).is_empty();
        let is_added = is_free
            && space.may_grow(process, new - old)
            && space.ranges.insert(Mapping::new(more.clone(), Content::Zeros, READ | WRITE)).is_ok();
        space.ranges.join_around(&more);
        is_added
    } else {
        new == old || space.unmap(process, &(new..old)).is_ok()
    };
    if !is_done {
        return end;
    }
    process.set_heap_end(wanted);
    wanted
}

fn add_page(process: Process, page: u64) -> Option<()> {
    let frame = Frame::zeroed()?;
    tables::map(root_of(process), page, frame.address(), page_flags(READ | WRITE))?;
    frame.into_address();
    Some(())
}

pub fn grow(process: Process, more: i64) -> Option<u64> {
    let locked = space(process);
    let old = end(process);
    let Some(more) = u64::try_from(more).ok().and_then(whole_pages) else { return Some(old) };
    let new = old.checked_add(more).filter(|&new| new <= HEAP.end)?;
    (new - HEAP.start <= limits::get(process, Limit::Data)).then_some(())?;
    if (old..new).step_by(PAGE as usize).try_for_each(|page| add_page(process, page)).is_none() {
        drop_pages(process, old..new);
        drop(locked);
        log!("[app] pid {} asked for {more} more bytes, and no memory is free", process.id());
        memory_use::end_the_largest();
        return None;
    }
    process.set_heap_end(new);
    Some(old)
}
