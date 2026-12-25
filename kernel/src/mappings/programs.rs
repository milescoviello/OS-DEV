use core::ffi::{c_int, c_long, c_ulong};
use core::sync::atomic::Ordering::Relaxed;

use capi::export;

use super::map::{ANYWHERE, At};
use super::*;
use crate::descriptors::{memory_file_of, node_of, process_of};
use crate::memory::tables;
use crate::memory_files::File;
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
    const COLD: c_int = 20;
    const SWAP_OUT: c_int = 21;
    const JOIN: c_int = 25;
    if len == 0 {
        return None;
    }
    match advice {
        NOT_NEEDED => change::discard(process, start, len),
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
    map_file_at(process, path, None, len, 0, is_shared)
}

pub fn map_file_at(
    process: Process,
    path: &[u8],
    at: Option<u64>,
    len: u64,
    offset: u64,
    is_shared: bool,
) -> Option<u64> {
    map::map_file(process, at.map_or(ANYWHERE, At::Exactly), path, len, offset, is_shared)
}

fn mapper_of(file: File, offset: u64) -> Option<(Process, u64, u64)> {
    let current = Process::current();
    Process::alive().filter(|&process| Some(process) != current).find_map(|process| {
        let space = space(process);
        let is_it = |mapping: &&Mapping| {
            matches!(&mapping.content, Content::MemoryFile { file: mapped, .. } if mapped.file() == file)
        };
        let address = space.ranges.all().iter().find(is_it)?.start + offset;
        Some((process, address, tables::translate(root_of(process), address)?))
    })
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

pub fn heap_base() -> u64 {
    heap::HEAP.start
}

pub fn sbrk(more: c_long) -> u64 {
    own(|process| heap::grow(process, more)).unwrap_or(NO_ADDRESS)
}

pub fn set_break(end: u64) {
    if let Some(process) = Process::current() {
        heap::shrink(process, end);
    }
}

pub fn mmap(len: u64) -> u64 {
    address(own(|process| map::map_zeros(process, ANYWHERE, len)))
}

pub fn mmap_fixed(start: u64, len: u64) -> u64 {
    address(own(|process| map::map_zeros(process, At::Exactly(start), len)))
}

pub fn mmap_hint(start: u64, len: u64) -> u64 {
    address(own(|process| map::map_zeros(process, At::IfFree(start), len)))
}

pub fn mmap_memfd_ex(number: c_int, len: u64, offset: u64, protection: c_int, is_private: c_int) -> u64 {
    address(own(|process| {
        let file = memory_file_of(process, number)?;
        map::map_memory_file(process, file.file(), len, offset, access(protection), is_private == 0)
    }))
}

pub fn mmap_drm(number: c_int, len: u64, offset: u64) -> u64 {
    address(own(|process| map::map_graphics(process, node_of(process, number)?, len, offset)))
}

pub fn munmap(start: u64, len: u64) -> c_int {
    status(own(|process| {
        let range = start..start.checked_add(whole_pages(len)?)?;
        start.is_multiple_of(PAGE).then(|| space(process).unmap(process, &range).ok())?
    }))
}

pub fn mremap(start: u64, old_len: u64, new_len: u64, flags: c_int) -> u64 {
    const MAY_MOVE: c_int = 1;
    own(|process| change::resize(process, start, old_len, new_len, flags & MAY_MOVE != 0)).unwrap_or(NO_ADDRESS)
}

pub fn mprotect(start: u64, len: u64, protection: c_int) -> c_int {
    status(own(|process| change::protect(process, start, len, access(protection))))
}

pub fn msync(start: u64, len: u64) -> c_int {
    status(own(|process| {
        space(process).write_back(process, &(start..start.saturating_add(len)));
        Some(())
    }))
}

pub fn madvise(start: u64, len: u64, advice: c_int) -> c_int {
    counted(own(|process| advise(process, start, len, advice)))
}

export! {
    fn mappings_test_library_address() { report::test_library_address() }
}

export! {
    unsafe fn app_memfd_mapper_at(index: c_int, offset: c_ulong, address: *mut u64, frame: *mut u64) -> c_int {
        let Some((process, found, physical)) = File::get(index).and_then(|file| mapper_of(file, offset)) else { return -1 };
        address.write(found);
        frame.write(physical);
        process.id()
    }
    unsafe fn app_fault_kinds(
        from_files: *mut u64, empty: *mut u64, copied: *mut u64, outdated: *mut u64, repairs: *mut u64,
    ) {
        let counts = &fault::COUNTS;
        let values = [&counts.from_files, &counts.empty, &counts.copied, &counts.outdated, &crate::task::REPAIRS];
        for (out, value) in [from_files, empty, copied, outdated, repairs].into_iter().zip(values) {
            out.write(value.load(Relaxed));
        }
    }
}
