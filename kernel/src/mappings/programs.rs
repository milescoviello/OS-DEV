use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};
use core::sync::atomic::Ordering::Relaxed;

use capi::export;
use capi::memory::{slice, text};

use super::image::{Part, Source};
use super::map::{ANYWHERE, At};
use super::*;
use crate::bindings::{app, app_pidfd_process, app_t};
use crate::descriptors::{memory_file_of, node_of};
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
fn report_residency(process: Process, start: u64, len: u64, out: u64) -> Option<()> {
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
    // SAFETY: takes a plain number.
    let other = Process::find(unsafe { app_pidfd_process(other) }).filter(|other| !other.has_ended())?;
    let parent = |process: Process| process.get(|program| program.parent);
    let is_close = other == process || parent(other) == process.id() || parent(process) == other.id();
    (is_close && advice == COLD).then(|| change::mark_unused(other, start, len))?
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

export! {
    fn mappings_start(program: *mut app) {
        if let Some(process) = Process::of(program) { image::start(process); }
    }
    fn mappings_choose_address(program: *mut app) {
        if let Some(process) = Process::of(program) { image::choose_first_address(process); }
    }
    fn mappings_add(program: *mut app, start: u64, len: u64, protection: c_int) -> c_int {
        let part = |end| Part { range: start..end, access: access(protection), file: None };
        let end = start.checked_add(len);
        status(Process::of(program).and_then(|process| image::add(process, part(end?))))
    }
    fn mappings_fork(child: *mut app, parent: *mut app) -> c_int {
        status(Process::of(child).zip(Process::of(parent)).and_then(|(child, parent)| image::fork(child, parent)))
    }
    fn mappings_begin_exec(program: *mut app) {
        if let Some(process) = Process::of(program) { image::begin_exec(process); }
    }
    fn mappings_finish_exec(program: *mut app, is_started: c_int) {
        if let Some(process) = Process::of(program) { image::finish_exec(process, is_started != 0); }
    }
    fn mappings_end(program: *mut app) {
        if let Some(process) = Process::of(program) { image::end(process); }
    }
    fn mappings_test_library_address() { report::test_library_address() }
    fn app_aslr_base(id: c_int) -> u64 { address(Process::find_or_current(id).map(image::first_address)) }
    fn app_heap_base() -> u64 { heap::HEAP.start }
    fn app_sbrk(more: c_long) -> u64 { own(|process| heap::grow(process, more)).unwrap_or(NO_ADDRESS) }
    fn app_set_break(end: u64) {
        if let Some(process) = Process::current() { heap::shrink(process, end); }
    }
    fn app_mmap(len: u64) -> u64 { address(own(|process| map::map_zeros(process, ANYWHERE, len))) }
    fn app_mmap_fixed(start: u64, len: u64) -> u64 {
        address(own(|process| map::map_zeros(process, At::Exactly(start), len)))
    }
    fn app_mmap_hint(start: u64, len: u64) -> u64 {
        address(own(|process| map::map_zeros(process, At::IfFree(start), len)))
    }
    fn app_mmap_huge(len: u64) -> u64 { address(own(|process| map::map_huge_zeros(process, len))) }
    fn app_ringbuf(len: u64) -> u64 { address(own(|process| map::map_ring(process, len))) }
    fn app_mmap_memfd_ex(number: c_int, len: u64, offset: u64, protection: c_int, is_private: c_int) -> u64 {
        address(own(|process| {
            let file = memory_file_of(process, number)?;
            map::map_memory_file(process, file.file(), len, offset, access(protection), is_private == 0)
        }))
    }
    fn app_mmap_drm(number: c_int, len: u64, offset: u64) -> u64 {
        address(own(|process| map::map_graphics(process, node_of(process, number)?, len, offset)))
    }
    fn app_munmap(start: u64, len: u64) -> c_int {
        status(own(|process| {
            let range = start..start.checked_add(whole_pages(len)?)?;
            start.is_multiple_of(PAGE).then(|| space(process).unmap(process, &range).ok())?
        }))
    }
    fn app_mremap(start: u64, old_len: u64, new_len: u64, flags: c_int) -> u64 {
        const MAY_MOVE: c_int = 1;
        own(|process| change::resize(process, start, old_len, new_len, flags & MAY_MOVE != 0)).unwrap_or(NO_ADDRESS)
    }
    fn app_mprotect(start: u64, len: u64, protection: c_int) -> c_int {
        status(own(|process| change::protect(process, start, len, access(protection))))
    }
    fn app_mseal(start: u64, len: u64) -> c_int {
        counted(own(|process| change::seal(process, start, len).map(|count| count as u64)))
    }
    fn app_msync(start: u64, len: u64) -> c_int {
        status(own(|process| {
            space(process).write_back(process, &(start..start.saturating_add(len)));
            Some(())
        }))
    }
    fn app_mlock(start: u64, len: u64) -> c_int { status(own(|process| change::lock(process, start, len, true))) }
    fn app_munlock(start: u64, len: u64) -> c_int { status(own(|process| change::lock(process, start, len, false))) }
    fn app_mlockall(flags: c_int) -> c_int {
        const PRESENT: c_int = 1;
        const FUTURE: c_int = 2;
        status(own(|process| change::lock_all(process, flags & PRESENT != 0, flags & FUTURE != 0)))
    }
    fn app_munlockall() -> c_int { status(Process::current().map(change::unlock_all)) }
    fn app_mincore(start: u64, len: u64, out: *mut u8) -> c_int {
        status(own(|process| report_residency(process, start, len, out.addr() as u64)))
    }
    fn app_madvise(start: u64, len: u64, advice: c_int) -> c_int {
        counted(own(|process| advise(process, start, len, advice)))
    }
    fn app_process_madvise(other: c_int, start: u64, len: u64, advice: c_int) -> c_int {
        counted(own(|process| advise_other(process, other, start, len, advice)))
    }
    fn app_swap_out(start: u64, len: u64) -> c_int { counted(own(|process| change::swap_out(process, start, len))) }
    fn app_uffd_register(start: u64, len: u64) -> c_int { status(own(|process| supply::watch(process, start, len))) }
    fn app_uffd_read() -> c_long { supply::next_wanted().map_or(-1, |address| address as c_long) }
    fn app_vma_count(program: *mut app_t) -> c_int {
        Process::of(program.cast()).map_or(0, super::count) as c_int
    }
    fn mappings_is_shared(at: u64) -> c_int {
        own(|process| Some(space(process).ranges.find(at)?.is_shared)).unwrap_or(false).into()
    }
}

export! {
    unsafe fn mappings_add_file(
        program: *mut app, path: *const c_char, start: u64, len: u64, offset: u64, filled: u64, protection: c_int,
    ) -> c_int {
        let source = Source { path: text(path), offset, filled };
        let part = |end| Part { range: start..end, access: access(protection), file: Some(source) };
        let end = start.checked_add(len);
        status(Process::of(program).and_then(|process| image::add(process, part(end?))))
    }
    unsafe fn app_mmap_file(path: *const c_char, len: u64, is_shared: c_int) -> u64 {
        address(own(|process| map::map_file(process, ANYWHERE, text(path), len, 0, is_shared != 0)))
    }
    unsafe fn app_mmap_file_at(path: *const c_char, start: u64, len: u64, offset: u64, is_shared: c_int) -> u64 {
        let at = if start == 0 { ANYWHERE } else { At::Exactly(start) };
        address(own(|process| map::map_file(process, at, text(path), len, offset, is_shared != 0)))
    }
    unsafe fn app_shm_open(name: *const c_char, size: u64) -> u64 {
        address(own(|process| map::map_named(process, text(name), size)))
    }
    unsafe fn app_uffd_copy(to: u64, data: *const c_void, len: u64) -> c_int {
        status(supply::supply(to, slice(data.cast(), len as usize)))
    }
    unsafe fn app_vma_info(
        program: *mut app_t, index: c_int, start: *mut u64, len: *mut u64, protection: *mut c_int,
    ) -> c_int {
        let found = Process::of(program.cast()).and_then(|process| {
            let space = space(process);
            let mapping = space.ranges.all().get(usize::try_from(index).ok()?)?;
            Some((mapping.start, mapping.len(), mapping.access))
        });
        let Some((found_start, found_len, access)) = found else { return -1 };
        start.write(found_start);
        len.write(found_len);
        protection.write(access.into());
        0
    }
    unsafe fn mappings_place(program: *mut app, at: u64, out: *mut c_char, offset: *mut u64) -> c_int {
        let Some((path, found)) = Process::of(program).and_then(|process| report::place_of(process, at)) else { return -1 };
        let path = path.as_c().to_bytes_with_nul();
        out.copy_from_nonoverlapping(path.as_ptr().cast(), path.len());
        offset.write(found);
        0
    }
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
