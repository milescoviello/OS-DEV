use crate::files::open_path::OpenPath;
use alloc::sync::Arc;
use core::ffi::{c_int, c_long};

pub use super::change::{NotResized, Where};
pub use super::map::{ANYWHERE, At, Sharing};
use super::ranges::AtFork;
use super::write_back::Tables;
use super::*;
use crate::descriptors::{
    memory_file_of, process_of,
    programs::{on_guests, on_node, on_pcm},
};
use crate::user;

const NO_ADDRESS: u64 = u64::MAX;

fn address(found: Option<u64>) -> u64 {
    found.unwrap_or(0)
}

fn status(done: Option<()>) -> c_int {
    if done.is_some() { 0 } else { -1 }
}

fn counted(done: Option<u64>) -> c_int {
    done.map_or(-1, |count| count as c_int)
}

fn own<T>(run: impl FnOnce(Process) -> Option<T>) -> Option<T> {
    Process::current().and_then(run)
}

fn access(protection: c_int) -> u8 {
    protection as u8 & (READ | WRITE | EXECUTE)
}

/// The answer goes out in parts, because the program's memory may not be touched while its space is locked.
pub fn report_residency(process: Process, start: u64, len: u64, out: u64) -> Option<()> {
    const AT_ONCE: u64 = 256;
    let pages = whole_pages(len)? / PAGE;
    for first in (0..pages).step_by(AT_ONCE as usize) {
        let mut part = [0; AT_ONCE as usize];
        let part = &mut part[..(pages - first).min(AT_ONCE) as usize];
        change::mark_present_pages(process, start.checked_add(first * PAGE)?, part)?;
        user::write(out.checked_add(first)?, part).then_some(())?;
    }
    Some(())
}

fn advise(process: Process, start: u64, len: u64, advice: c_int) -> Option<u64> {
    const NOT_NEEDED: c_int = 4;
    const NOT_FOR_CHILDREN: c_int = 10;
    const FOR_CHILDREN: c_int = 11;
    const HUGE_PAGES: c_int = 14;
    const ONLY_SMALL_PAGES: c_int = 15;
    const EMPTY_FOR_CHILDREN: c_int = 18;
    const KEPT_FOR_CHILDREN: c_int = 19;
    const COLD: c_int = 20;
    const SWAP_OUT: c_int = 21;
    const JOIN: c_int = 25;
    if len == 0 {
        return None;
    }
    match advice {
        NOT_NEEDED => change::discard(process, start, len),
        HUGE_PAGES => change::allow_huge_pages(process, start, len, true),
        ONLY_SMALL_PAGES => change::allow_huge_pages(process, start, len, false),
        NOT_FOR_CHILDREN => change::choose_for_fork(process, start, len, AtFork::Missing),
        EMPTY_FOR_CHILDREN => change::choose_for_fork(process, start, len, AtFork::Empty),
        FOR_CHILDREN | KEPT_FOR_CHILDREN => change::choose_for_fork(process, start, len, AtFork::Copied),
        COLD => change::mark_unused(process, start, len),
        SWAP_OUT => change::swap_out(process, start, len),
        JOIN => Some(change::join_pages(process, start, len).unwrap_or(0)),
        _ => Some(0),
    }
}

/// Only for a parent, a child or itself, and only for what cannot harm them.
fn advise_other(process: Process, other: c_int, start: u64, len: u64, advice: c_int) -> Option<u64> {
    const COLD: c_int = 20;
    let other = Process::find(process_of(other)?).filter(|other| !other.has_ended())?;
    (other.is_close_to(process) && advice == COLD).then(|| change::mark_unused(other, start, len))?
}

pub fn map_file(process: Process, path: &[u8], len: u64, is_shared: bool) -> Option<u64> {
    let sharing = if is_shared { Sharing::ToWrite } else { Sharing::Private };
    map_file_at(process, Arc::new(OpenPath::new(path)?), ANYWHERE, len, 0, sharing)
}

pub fn map_file_at(
    process: Process,
    path: Arc<OpenPath>,
    at: At,
    len: u64,
    offset: u64,
    sharing: Sharing,
) -> Option<u64> {
    map::map_file(process, at, path, len, offset, sharing)
}

pub fn aslr_base(id: c_int) -> u64 {
    address(Process::find_or_current(id).map(image::first_address))
}

pub fn mmap_huge(len: u64) -> u64 {
    address(own(|process| map::map_huge_zeros(process, len)))
}

pub fn ringbuf(len: u64) -> u64 {
    address(own(|process| map::map_ring(process, len)))
}

pub fn mseal(start: u64, len: u64) -> c_int {
    counted(own(|process| change::seal(process, start, len).map(|count| count as u64)))
}

pub fn is_mapped(start: u64, len: u64) -> bool {
    let is_covered = |process: Process| Some(space(process).ranges.is_covered(&pages_around(start, len)?));
    Process::current().and_then(is_covered).unwrap_or(false)
}

pub fn may_be_written(start: u64, len: u64) -> bool {
    let may_be = |process: Process| {
        let range = pages_around(start, len)?;
        Some(space(process).ranges.within(&range).iter().all(|mapping| mapping.may_be_written))
    };
    Process::current().and_then(may_be).unwrap_or(false)
}

pub fn locked_bytes(process: Process) -> u64 {
    space(process).ranges.all().iter().filter(|mapping| mapping.is_locked).map(Mapping::len).sum()
}

pub fn mlock(start: u64, len: u64) -> c_int {
    status(own(|process| change::lock(process, start, len, true)))
}

pub fn munlock(start: u64, len: u64) -> c_int {
    status(own(|process| change::lock(process, start, len, false)))
}

pub fn mlockall(flags: c_int) -> c_int {
    const PRESENT: c_int = 1;
    const FUTURE: c_int = 2;
    status(own(|process| change::lock_all(process, flags & PRESENT != 0, flags & FUTURE != 0)))
}

pub fn munlockall() -> c_int {
    status(Process::current().map(change::unlock_all))
}

pub fn process_madvise(other: c_int, start: u64, len: u64, advice: c_int) -> c_int {
    counted(own(|process| advise_other(process, other, start, len, advice)))
}

pub fn swap_out(start: u64, len: u64) -> c_int {
    counted(own(|process| change::swap_out(process, start, len)))
}

pub fn uffd_register(start: u64, len: u64) -> c_int {
    status(own(|process| supply::watch(process, start, len)))
}

pub fn uffd_read() -> c_long {
    supply::next_wanted().map_or(-1, |address| address as c_long)
}

pub fn sbrk(more: c_long) -> u64 {
    own(|process| heap::grow(process, more)).unwrap_or(NO_ADDRESS)
}

pub fn mmap(len: u64) -> u64 {
    address(own(|process| map::map_zeros(process, ANYWHERE, len, false, false)))
}

pub fn map_memory_file(
    number: c_int,
    at: At,
    len: u64,
    offset: u64,
    protection: c_int,
    sharing: Sharing,
) -> Option<u64> {
    own(|process| {
        let file = memory_file_of(process, number)?;
        map::map_memory_file(process, at, file.file(), len, offset, access(protection), sharing)
    })
}

pub fn map_guests(number: c_int, at: At, len: u64, offset: u64, protection: c_int) -> Option<u64> {
    own(|process| on_guests(number, |handle| map::map_guests(process, at, handle, len, offset, access(protection)))?)
}

pub fn map_graphics(number: c_int, at: At, len: u64, offset: u64, protection: c_int) -> Option<u64> {
    own(|process| on_node(number, |node| map::map_graphics(process, at, node, len, offset, access(protection)))?)
}

pub fn map_sound(number: c_int, at: At, len: u64, protection: c_int) -> Option<u64> {
    own(|process| on_pcm(number, |device| map::map_sound(process, at, device, len, access(protection)))?)
}

pub fn munmap(start: u64, len: u64) -> c_int {
    status(own(|process| {
        let range = start..start.checked_add(whole_pages(len)?)?;
        start.is_multiple_of(PAGE).then(|| space(process).unmap(process, &range).ok())?
    }))
}

pub fn detach(start: u64) -> c_int {
    status(own(|process| {
        let mut space = space(process);
        let range = space.ranges.find(start).map(|mapping| mapping.start..mapping.end)?;
        (range.start == start).then(|| space.unmap(process, &range).ok())?
    }))
}

pub fn resize(start: u64, old_len: u64, new_len: u64, to: Where) -> core::result::Result<u64, NotResized> {
    change::resize(Process::current().ok_or(NotResized::NotThere)?, start, old_len, new_len, to)
}

pub fn mremap(start: u64, old_len: u64, new_len: u64, flags: c_int) -> u64 {
    const MAY_MOVE: c_int = 1;
    let to = if flags & MAY_MOVE != 0 { Where::Anywhere } else { Where::Here };
    resize(start, old_len, new_len, to).unwrap_or(NO_ADDRESS)
}

pub fn mprotect(start: u64, len: u64, protection: c_int) -> c_int {
    status(own(|process| change::protect(process, start, len, access(protection))))
}

pub fn msync(start: u64, len: u64) -> c_int {
    status(own(|process| {
        let range = start..start.checked_add(len)?.checked_next_multiple_of(PAGE)?;
        let space = space(process);
        space.write_back(&Tables::of(process), &range);
        space.ranges.is_covered(&range).then_some(())
    }))
}

pub fn madvise(start: u64, len: u64, advice: c_int) -> c_int {
    counted(own(|process| advise(process, start, len, advice)))
}
