use core::sync::atomic::{AtomicU64, Ordering::*};

use super::*;
use crate::memory::frames::Frame;
use crate::memory::swap;
use crate::memory::tables::{self, COPY_ON_WRITE, HUGE, PRESENT, SWAPPED};
use crate::memory::window;
use crate::task;

const WRITES: u64 = 1 << 1;
const FETCHES: u64 = 1 << 4;
const PAGES_AROUND: u64 = 16;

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
    let Some(new) = Frame::new() else { return Step::Refused };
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

fn bring_back(page: u64, mapping: Option<&Mapping>, value: u64) -> Option<()> {
    let frame = Frame::new()?;
    swap::take((value / PAGE) as usize, &frame)?;
    tables::map(
        tables::root(),
        page,
        frame.address(),
        page_flags(mapping.map_or(READ | WRITE, |mapping| mapping.access)),
    )?;
    frame.into_address();
    Some(())
}

fn map_empty(page: u64, access: u8) -> Option<()> {
    let frame = Frame::zeroed()?;
    tables::map(tables::root(), page, frame.address(), page_flags(access))?;
    frame.into_address();
    COUNTS.empty.fetch_add(1, Relaxed);
    Some(())
}

fn map_empty_huge(address: u64) -> Option<()> {
    let run = frames::huge_run()?;
    // SAFETY: nobody else knows these frames yet.
    unsafe { window::<u8>(run).write_bytes(0, HUGE_PAGE as usize) };
    let is_mapped = tables::map_huge(address & !(HUGE_PAGE - 1), run, page_flags(READ | WRITE));
    if is_mapped.is_none() {
        frames::release_run(run, HUGE_PAGE / PAGE);
    }
    is_mapped
}

/// A program that uses a buffer usually uses all of it, so the pages behind come along.
fn map_memory_file(mapping: &Mapping, page: u64) -> Option<()> {
    let Content::MemoryFile { file, offset } = &mapping.content else { return None };
    let flags = page_flags(mapping.access);
    let flags = if mapping.is_shared || flags & WRITABLE == 0 { flags } else { flags & !WRITABLE | COPY_ON_WRITE };
    let end = mapping.end.min(page + PAGES_AROUND * PAGE);
    let mut count = 0;
    for address in (page..end).step_by(PAGE as usize) {
        if tables::entry(address) != 0 {
            break;
        }
        let Some(frame) = file.file().frame_at(offset + (address - mapping.start)).and_then(Frame::shared) else {
            break;
        };
        tables::map(tables::root(), address, frame.address(), flags)?;
        frame.into_address();
        count += 1;
    }
    (count > 0).then_some(())
}

fn resolve(process: Process, address: u64, access: u8) -> Step {
    let page = page_of(address);
    let space = space(process);
    let mapping = space.ranges.find(address);
    let entry = tables::pages(tables::root(), page..page + PAGE).next().map(|(_, entry)| entry);
    let value = entry.map_or(0, |entry| entry.load(Relaxed));
    if let Some(entry) = entry.filter(|_| value & PRESENT != 0) {
        let page = if value & HUGE != 0 { page & !(HUGE_PAGE - 1) } else { page };
        return on_present_page(process, mapping, page, entry, access);
    }
    if value & SWAPPED != 0 {
        return done(bring_back(page, mapping, value));
    }
    let Some(mapping) = mapping.filter(|mapping| allows(mapping, access)) else { return Step::Refused };
    if mapping.is_watched && supply::is_supplied_by_itself(process) {
        return Step::AskProgram;
    }
    match &mapping.content {
        Content::Zeros => done(map_empty(page, mapping.access)),
        Content::HugeZeros => done(map_empty_huge(address)),
        Content::MemoryFile { .. } => done(map_memory_file(mapping, page)),
        Content::File { .. } => Step::ReadFile(mapping.clone()),
    }
}

fn count_for(process: Process, reads_file: bool) {
    process.set(|program| if reads_file { program.majflt += 1 } else { program.minflt += 1 });
}

/// Does what the running program's access to an address needs, or says that the program may not do it.
pub fn handle(address: u64, error: u64) -> bool {
    let Some(process) = Process::current() else { return false };
    if task::repair_thread_pointer() {
        return true;
    }
    match resolve(process, address, access_of(error)) {
        Step::Done => count_for(process, false),
        Step::Refused => return false,
        Step::AskProgram => supply::ask_for(page_of(address)),
        Step::ReadFile(mapping) => {
            count_for(process, true);
            COUNTS.from_files.fetch_add(1, Relaxed);
            return fill::from_file(process, &mapping, page_of(address)).is_some();
        }
    }
    true
}
