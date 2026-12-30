use core::sync::atomic::{AtomicU64, Ordering::*};

use super::*;
use crate::files::shared_pages;
use crate::memory::frames::Frame;
use crate::memory::swap;
use crate::memory::tables::{self, COPY_ON_WRITE, HUGE, PRESENT, SWAPPED};
use crate::memory::window;
use crate::processes::activity;
use crate::task;

const WRITES: u64 = 1 << 1;
const FETCHES: u64 = 1 << 4;
pub(super) const PAGES_AROUND: u64 = 16;
/// The space is not locked while a file is read, so the page can be gone again.
const TRIES: usize = 3;

pub struct Counts {
    pub from_files: AtomicU64,
    pub empty: AtomicU64,
    pub copied: AtomicU64,
    pub outdated: AtomicU64,
}

pub static COUNTS: Counts = Counts {
    from_files: AtomicU64::new(0),
    empty: AtomicU64::new(0),
    copied: AtomicU64::new(0),
    outdated: AtomicU64::new(0),
};

enum Step {
    Done,
    Refused,
    ReadFile(Mapping),
    AskProgram,
}

fn done(result: Option<()>) -> Step {
    if result.is_some() { Step::Done } else { Step::Refused }
}

fn access_of(error: u64) -> u8 {
    match (error & WRITES != 0, error & FETCHES != 0) {
        (true, _) => WRITE,
        (_, true) => EXECUTE,
        _ => READ,
    }
}

fn allows(mapping: &Mapping, access: u8) -> bool {
    // The CPU cannot refuse only reads.
    if access == READ { mapping.access != 0 } else { mapping.allows(access) }
}

fn is_allowed_by(entry: u64, access: u8) -> bool {
    entry & USER != 0 && (access != WRITE || entry & WRITABLE != 0) && (access != EXECUTE || entry & NO_EXECUTE == 0)
}

/// Memory without a mapping, such as the heap and the first part of the stack, is always the program's to write.
fn copy_page(process: Process, mapping: Option<&Mapping>, page: u64, entry: &AtomicU64) -> Step {
    let value = entry.load(Relaxed);
    let old = value & ADDRESS;
    if mapping.is_some_and(|mapping| !mapping.allows(WRITE)) {
        return Step::Refused;
    }
    COUNTS.copied.fetch_add(1, Relaxed);
    let is_same_for_all = mapping.is_some_and(|mapping| mapping.is_shared);
    if is_same_for_all || frames::is_counted(old) && !frames::has_others(old) {
        entry.store(value & !COPY_ON_WRITE | WRITABLE, Release);
        tables::forget(page);
        return Step::Done;
    }
    let Some(new) = new_frame(Frame::new) else { return Step::Refused };
    // SAFETY: both frames are mapped in the window, and nobody else knows the new one.
    unsafe { window::<u8>(new.address()).copy_from_nonoverlapping(window(old), PAGE as usize) };
    entry.store(new.into_address() | value & (USER | NO_EXECUTE) | PRESENT | WRITABLE, Release);
    tables::forget(page);
    Leaving::new(process).add(old);
    Step::Done
}

fn on_present_page(process: Process, mapping: Option<&Mapping>, page: u64, entry: &AtomicU64, access: u8) -> Step {
    let value = entry.load(Relaxed);
    if access == WRITE && value & COPY_ON_WRITE != 0 {
        return copy_page(process, mapping, page, entry);
    }
    if is_allowed_by(value, access) {
        COUNTS.outdated.fetch_add(1, Relaxed);
        tables::forget(page);
        return Step::Done;
    }
    let allowing = mapping.filter(|mapping| allows(mapping, access));
    done(allowing.and_then(|mapping| tables::protect_entry(page, entry, page_flags(mapping.access))))
}

fn bring_back(root: u64, page: u64, mapping: Option<&Mapping>, value: u64) -> Option<()> {
    let frame = Frame::new()?;
    let slot = (value / PAGE) as usize;
    swap::read(slot, &frame)?;
    tables::map(root, page, frame.address(), page_flags(mapping.map_or(READ | WRITE, |mapping| mapping.access)))?;
    frame.into_address();
    swap::release(slot);
    Some(())
}

fn map_empty(root: u64, page: u64, access: u8) -> Option<()> {
    let frame = new_frame(Frame::zeroed)?;
    tables::map(root, page, frame.address(), page_flags(access))?;
    frame.into_address();
    COUNTS.empty.fetch_add(1, Relaxed);
    Some(())
}

/// The pages of a program that uses much memory take fewer entries this way, which the CPU has only a few of. A small
/// program would only wait for the zeros.
fn wants_huge_page(space: &Space, mapping: &Mapping, root: u64, address: u64) -> bool {
    const PAGES_BEFORE: u32 = 2048;
    const SHARE_THAT_STAYS_FREE: u64 = 8;
    let start = address & !(HUGE_PAGE - 1);
    let is_right = !mapping.is_shared && !mapping.has_only_small_pages && !mapping.is_locked;
    is_right
        && space.pages_filled.load(Relaxed) >= PAGES_BEFORE
        && start >= mapping.start
        && start + HUGE_PAGE <= mapping.end
        && !tables::has_pages(root, address)
        && frames::bytes_free() > frames::bytes_of_ram() / SHARE_THAT_STAYS_FREE
}

fn map_zeros(process: Process, space: &Space, mapping: &Mapping, root: u64, address: u64) -> Option<()> {
    let is_huge = !process.has_only_small_pages() && wants_huge_page(space, mapping, root, address);
    if is_huge && map_empty_huge(process, root, address, mapping.access).is_some() {
        return Some(());
    }
    space.pages_filled.fetch_add(1, Relaxed);
    map_empty(root, page_of(address), mapping.access)
}

fn map_empty_huge(process: Process, root: u64, address: u64, access: u8) -> Option<()> {
    let run = frames::huge_run()?;
    // SAFETY: nobody else knows these frames yet.
    unsafe { window::<u8>(run).write_bytes(0, HUGE_PAGE as usize) };
    let Some(table_before) = tables::map_huge(root, address & !(HUGE_PAGE - 1), run, page_flags(access)) else {
        frames::release_run(run, HUGE_PAGE / PAGE);
        return None;
    };
    if let Some(table) = table_before {
        Leaving::new(process).add(table.into_address());
    }
    Some(())
}

pub(super) fn flags_of_shared_page(mapping: &Mapping) -> u64 {
    let flags = page_flags(mapping.access);
    if mapping.is_shared || flags & WRITABLE == 0 { flags } else { flags & !WRITABLE | COPY_ON_WRITE }
}

fn new_frame(take: fn() -> Option<Frame>) -> Option<Frame> {
    const ROOM: u64 = 8 << 20;
    take().or_else(|| {
        shared_pages::make_room(|| frames::bytes_free() >= ROOM);
        take()
    })
}

fn map_copy(root: u64, page: u64, of: &Frame, flags: u64) -> Option<()> {
    let copy = new_frame(Frame::new)?;
    // SAFETY: both frames are mapped in the window, and nobody else knows the new one.
    unsafe { window::<u8>(copy.address()).copy_from_nonoverlapping(window(of.address()), PAGE as usize) };
    tables::map(root, page, copy.address(), flags)?;
    copy.into_address();
    COUNTS.copied.fetch_add(1, Relaxed);
    Some(())
}

/// The pages around come along if some program had them before, as on Linux.
fn map_known(root: u64, mapping: &Mapping, page: u64, access: u8) -> Option<()> {
    let Content::File { offset, pages: Some(pages), .. } = &mapping.content else { return None };
    for address in fill::block_around(mapping, page)?.step_by(PAGE as usize) {
        let at = address - mapping.start;
        let is_there = fill::is_all_from_file(mapping, at) && !fill::is_behind_the_file(mapping, address);
        if !is_there || tables::entry_in(root, address) != 0 {
            continue;
        }
        let Some(frame) = pages.present((offset + at) / PAGE) else { continue };
        if address == page && access == WRITE && !mapping.is_shared {
            map_copy(root, page, &frame, page_flags(mapping.access))?;
        } else {
            tables::map(root, address, frame.address(), flags_of_shared_page(mapping))?;
            frame.into_address();
        }
    }
    (tables::entry_in(root, page) != 0).then_some(())
}

/// A program that uses a buffer usually uses all of it, so the pages behind come along.
fn map_memory_file(root: u64, mapping: &Mapping, page: u64) -> Option<()> {
    let Content::MemoryFile { file, offset } = &mapping.content else { return None };
    let flags = flags_of_shared_page(mapping);
    let end = mapping.end.min(page + PAGES_AROUND * PAGE);
    let mut count = 0;
    for address in (page..end).step_by(PAGE as usize) {
        if tables::entry(address) != 0 {
            break;
        }
        let Some(frame) = file.file().frame_at(offset + (address - mapping.start)).and_then(Frame::shared) else {
            break;
        };
        tables::map(root, address, frame.address(), flags)?;
        frame.into_address();
        count += 1;
    }
    (count > 0).then_some(())
}

fn resolve(process: Process, space: &Space, root: u64, address: u64, access: u8) -> Step {
    let page = page_of(address);
    let mapping = space.ranges.find(address);
    let entry = tables::pages(root, page..page + PAGE).next().map(|(_, entry)| entry);
    let value = entry.map_or(0, |entry| entry.load(Relaxed));
    if let Some(entry) = entry.filter(|_| value & PRESENT != 0) {
        let page = if value & HUGE != 0 { page & !(HUGE_PAGE - 1) } else { page };
        return on_present_page(process, mapping, page, entry, access);
    }
    if value & SWAPPED != 0 {
        return done(bring_back(root, page, mapping, value));
    }
    let Some(mapping) = mapping.filter(|mapping| allows(mapping, access)) else { return Step::Refused };
    if mapping.is_watched && supply::is_supplied_by_itself(process) {
        return Step::AskProgram;
    }
    match &mapping.content {
        Content::Zeros => done(map_zeros(process, space, mapping, root, address)),
        Content::HugeZeros => done(map_empty_huge(process, root, address, READ | WRITE)),
        Content::MemoryFile { .. } => done(map_memory_file(root, mapping, page)),
        Content::File { .. } => match map_known(root, mapping, page, access) {
            Some(()) => Step::Done,
            None => Step::ReadFile(mapping.clone()),
        },
    }
}

/// A page that comes to be after a fork would belong to one of the two only.
pub(super) fn fill_shared(process: Process, space: &Space) -> Option<()> {
    let is_filled = |mapping: &&Mapping| mapping.is_shared && matches!(mapping.content, Content::Zeros);
    let root = root_of(process);
    for mapping in space.ranges.within(&(0..u64::MAX)).iter().filter(is_filled) {
        for page in (mapping.start..mapping.end).step_by(PAGE as usize) {
            let entry = tables::pages(root, page..page + PAGE).next().map_or(0, |(_, entry)| entry.load(Relaxed));
            if entry & PRESENT == 0 {
                map_empty(root, page, mapping.access)?;
            }
        }
    }
    Some(())
}

fn count_for(process: Process, reads_file: bool) {
    let activity = activity(process);
    if reads_file { &activity.major_faults } else { &activity.minor_faults }.fetch_add(1, Relaxed);
}

/// Does what the running program's access to an address needs, or says that the program may not do it.
pub fn handle(address: u64, error: u64) -> bool {
    let Some(process) = Process::current() else { return false };
    if task::repair_thread_pointer() {
        return true;
    }
    for _ in 0..TRIES {
        let step = resolve(process, &space(process), tables::root(), address, access_of(error));
        match step {
            Step::Done => {
                count_for(process, false);
                return true;
            }
            Step::Refused => return false,
            Step::AskProgram => {
                supply::ask_for(page_of(address));
                return true;
            }
            Step::ReadFile(mapping) => {
                count_for(process, true);
                COUNTS.from_files.fetch_add(1, Relaxed);
                let page = page_of(address);
                if fill::is_behind_the_file(&mapping, page) {
                    return false;
                }
                if fill::is_known_now(&mapping, page) {
                    continue;
                }
                return fill::one_page(process, &mapping, page).is_some();
            }
        }
    }
    true
}

/// A page of a mapped file that the file does not have, which Linux tells from memory that is not there.
pub fn is_behind_a_file(process: Process, address: u64) -> bool {
    let mapping = space(process).ranges.find(address).cloned();
    mapping.is_some_and(|mapping| fill::is_behind_the_file(&mapping, page_of(address)))
}

fn prepare_for_other(process: Process, address: u64, access: u8) -> Option<()> {
    let root = root_of(process);
    (0..TRIES).find_map(|_| {
        let step = resolve(process, &space(process), root, address, access);
        match step {
            Step::Done => Some(Some(())),
            Step::ReadFile(mapping) => fill::one_page(process, &mapping, page_of(address)).is_none().then_some(None),
            Step::Refused | Step::AskProgram => Some(None),
        }
    })?
}

pub fn bring_in(process: Process, start: u64, len: u64) -> Option<()> {
    pages_around(start, len)?.step_by(PAGE as usize).try_for_each(|page| {
        let access = space(process).ranges.find(page).map(|mapping| mapping.access & (READ | WRITE))?;
        let access = if access & WRITE != 0 { WRITE } else { access };
        prepare_for_other(process, page, access)
    })
}

/// A debugger changes code, which the program itself may not and other programs share.
fn take_own_copy(process: Process, page: u64) -> Option<()> {
    let _space = space(process);
    let (_, entry) = tables::pages(root_of(process), page..page + PAGE).next()?;
    let value = entry.load(Relaxed);
    let old = value & ADDRESS;
    if value & PRESENT == 0 || value & HUGE != 0 {
        return None;
    }
    if frames::is_counted(old) && !frames::has_others(old) {
        return Some(());
    }
    let new = Frame::new()?;
    // SAFETY: both frames are mapped in the window, and nobody else knows the new one.
    unsafe { window::<u8>(new.address()).copy_from_nonoverlapping(window(old), PAGE as usize) };
    entry.store(new.into_address() | value & !ADDRESS, Release);
    Leaving::new(process).add(old);
    Some(())
}

/// The caller stays inside one page.
pub fn read_other(process: Process, address: u64, out: &mut [u8]) -> Option<()> {
    prepare_for_other(process, address, READ)?;
    let _space = space(process);
    let from = tables::translate(root_of(process), address)?;
    // SAFETY: the page stays while the space is locked, and the window maps it.
    unsafe { window::<u8>(from).copy_to_nonoverlapping(out.as_mut_ptr(), out.len()) };
    Some(())
}

pub fn write_other(process: Process, address: u64, data: &[u8], is_forced: bool) -> Option<()> {
    if prepare_for_other(process, address, WRITE).is_none() {
        let is_shared = space(process).ranges.find(address)?.is_shared;
        (is_forced && !is_shared).then_some(())?;
        prepare_for_other(process, address, READ)?;
        take_own_copy(process, page_of(address))?;
    }
    let _space = space(process);
    let to = tables::translate(root_of(process), address)?;
    // The process can run on another CPU, which still knows the page that was shared.
    flush::others_forget_pages_of(root_of(process));
    // SAFETY: as in `read_other`.
    unsafe { window::<u8>(to).copy_from_nonoverlapping(data.as_ptr(), data.len()) };
    Some(())
}
