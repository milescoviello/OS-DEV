use core::sync::atomic::{AtomicU32, Ordering::*};

use super::layout::Layout;
use super::ranges::AtFork;
use super::unmap::{drop_pages, split_huge_at_ends};
use super::*;
use crate::memory::space::swapped;
use crate::memory::swap;
use crate::memory::tables::{self, ACCESSED, HUGE, PRESENT};
use crate::memory::window;

const MOST_JOINED: u64 = 16 * HUGE_PAGE;

/// Rounding down would change memory in front of `start`, which the program never asked for.
fn aligned_range(call: &str, start: u64, len: u64) -> Option<Range<u64>> {
    const MOST_REPORTS: u32 = 8;
    static REPORTS: AtomicU32 = AtomicU32::new(0);
    if start.is_multiple_of(PAGE) {
        return pages_around(start, len);
    }
    if REPORTS.fetch_add(1, Relaxed) < MOST_REPORTS {
        log!("[{call}] REFUSING unaligned start {start:#x}, {len} bytes");
    }
    None
}

pub fn protect(process: Process, start: u64, len: u64, access: u8) -> Option<()> {
    let range = aligned_range("mprotect", start, len)?;
    let mut space = space(process);
    let refuses = |mapping: &Mapping| mapping.is_sealed || access & WRITE != 0 && !mapping.may_be_written;
    let is_free = !space.ranges.within(&range).iter().any(refuses) && !space.cuts_huge(&range);
    let is_known = || !process.is_linux() && range.end <= Layout::of(process).area.end;
    (is_free && (space.ranges.is_covered(&range) || is_known())).then_some(())?;
    space.ranges.split_around(&range).ok()?;
    split_huge_at_ends(process, &range)?;
    space.ranges.within_mut(&range).iter_mut().for_each(|mapping| mapping.access = access);
    let flags = page_flags(access);
    for (address, entry) in tables::pages(root_of(process), range.clone()) {
        tables::protect_entry(address, entry, flags);
    }
    others_forget(process);
    space.ranges.join_around(&range);
    Some(())
}

pub fn seal(process: Process, start: u64, len: u64) -> Option<usize> {
    let end = start.checked_add(len).filter(|&end| end > start)?;
    let mut space = space(process);
    let sealed = space.ranges.within_mut(&(start..end));
    sealed.iter_mut().for_each(|mapping| mapping.is_sealed = true);
    Some(sealed.len()).filter(|&count| count > 0)
}

pub fn lock(process: Process, start: u64, len: u64, is_locked: bool) -> Option<()> {
    let range = pages_around(start, len)?;
    let limit = limits::get(process, Limit::LockedMemory);
    let mut space = space(process);
    space.ranges.is_covered(&range).then_some(())?;
    if is_locked {
        let is_new = |mapping: &&Mapping| !mapping.is_locked;
        let before: u64 = space.ranges.all().iter().filter(|mapping| mapping.is_locked).map(Mapping::len).sum();
        let new: u64 = space.ranges.within(&range).iter().filter(is_new).map(Mapping::len).sum();
        (before + new <= limit).then_some(())?;
    }
    let locked = space.ranges.within_mut(&range);
    locked.iter_mut().for_each(|mapping| mapping.is_locked = is_locked);
    (!locked.is_empty()).then_some(())
}

pub fn lock_all(process: Process, locks_present: bool, locks_new: bool) -> Option<()> {
    let limit = limits::get(process, Limit::LockedMemory);
    let mut space = space(process);
    if locks_present {
        (space.ranges.total() <= limit).then_some(())?;
        space.ranges.change_all(|mapping| mapping.is_locked = true);
    }
    space.locks_new = locks_new;
    Some(())
}

pub fn unlock_all(process: Process) {
    let mut space = space(process);
    space.ranges.change_all(|mapping| mapping.is_locked = false);
    space.locks_new = false;
}

pub fn mark_present_pages(process: Process, start: u64, out: &mut [u8]) -> Option<()> {
    let range = aligned_range("mincore", start, out.len() as u64 * PAGE)?;
    let space = space(process);
    space.ranges.is_covered(&range).then_some(())?;
    out.fill(0);
    for (address, entry) in tables::pages(root_of(process), range.clone()) {
        let value = entry.load(Relaxed);
        if value & PRESENT != 0 {
            let first = (address.max(range.start) - range.start) / PAGE;
            let count = if value & HUGE != 0 { HUGE_PAGE / PAGE } else { 1 };
            out.iter_mut().skip(first as usize).take(count as usize).for_each(|place| *place = 1);
        }
    }
    Some(())
}

/// Memory that is shared or locked stays, because it is not this program's alone to clear.
pub fn discard(process: Process, start: u64, len: u64) -> Option<u64> {
    let range = aligned_range("madvise", start, len)?;
    let space = space(process);
    let mut count = 0;
    for mapping in space.ranges.within(&range).iter().filter(|mapping| !mapping.is_shared && !mapping.is_locked) {
        let (start, end) = (range.start.max(mapping.start), range.end.min(mapping.end));
        // Part of a huge page cannot be given back by itself.
        let unit = if mapping.is_huge() { HUGE_PAGE } else { PAGE };
        count += drop_pages(process, start.next_multiple_of(unit)..end - end % unit);
    }
    Some(count)
}

pub fn allow_huge_pages(process: Process, start: u64, len: u64, is_allowed: bool) -> Option<u64> {
    let range = pages_around(start, len)?;
    let mut space = space(process);
    space.ranges.split_around(&range).ok()?;
    space.ranges.within_mut(&range).iter_mut().for_each(|mapping| mapping.has_only_small_pages = !is_allowed);
    space.ranges.join_around(&range);
    Some(0)
}

/// Only memory that belongs to nobody else can be empty for a child.
pub fn choose_for_fork(process: Process, start: u64, len: u64, at_fork: AtFork) -> Option<u64> {
    let range = pages_around(start, len)?;
    let mut space = space(process);
    let can_be_empty =
        |mapping: &Mapping| !mapping.is_shared && matches!(mapping.content, Content::Zeros | Content::HugeZeros);
    if at_fork == AtFork::Empty && !space.ranges.within(&range).iter().all(can_be_empty) {
        return None;
    }
    space.ranges.split_around(&range).ok()?;
    space.ranges.within_mut(&range).iter_mut().for_each(|mapping| mapping.at_fork = at_fork);
    space.ranges.join_around(&range);
    Some(0)
}

pub fn mark_unused(process: Process, start: u64, len: u64) -> Option<u64> {
    let mut count = 0;
    for (address, entry) in tables::pages(root_of(process), pages_around(start, len)?) {
        if entry.load(Relaxed) & (PRESENT | HUGE) == PRESENT {
            entry.fetch_and(!ACCESSED, Relaxed);
            tables::forget(address);
            count += 1;
        }
    }
    Some(count)
}

pub fn swap_out(process: Process, start: u64, len: u64) -> Option<u64> {
    let range = pages_around(start, len)?;
    let space = space(process);
    let mut count = 0;
    for mapping in space.ranges.within(&range).iter().filter(|mapping| !mapping.is_locked && !mapping.is_shared) {
        let part = range.start.max(mapping.start)..range.end.min(mapping.end);
        for (address, entry) in tables::pages(root_of(process), part) {
            let value = entry.load(Relaxed);
            if value & (PRESENT | HUGE) != PRESENT || frames::has_others(value & ADDRESS) {
                continue;
            }
            // First out of reach for every CPU, or a write during the copy would be lost.
            entry.store(0, Release);
            tables::forget(address);
            let slot = if others_forget(process) { swap::put(value & ADDRESS) } else { None };
            let Some(slot) = slot else {
                entry.store(value, Release);
                return Some(count);
            };
            entry.store(swapped(slot), Release);
            frames::release(value & ADDRESS);
            count += 1;
        }
    }
    Some(count)
}

/// The caller has made sure that no CPU can write to the pages.
fn join_run(root: u64, start: u64) -> Option<u64> {
    let run = frames::huge_run()?;
    for (address, entry) in tables::pages(root, start..start + HUGE_PAGE) {
        let from = window::<u8>(entry.load(Relaxed) & ADDRESS);
        // SAFETY: both frames are mapped in the window, and nobody else knows the new one.
        unsafe { window::<u8>(run + (address - start)).copy_from_nonoverlapping(from, PAGE as usize) };
    }
    let before = tables::replace_table(root, start, run, page_flags(READ | WRITE));
    if before.is_none() {
        frames::release_run(run, HUGE_PAGE / PAGE);
    }
    before
}

/// Huge pages need fewer entries. Only pages that are all present and nobody else's can become one.
pub fn join_pages(process: Process, start: u64, len: u64) -> Option<u64> {
    let mut space = space(process);
    let root = root_of(process);
    let mapping = space.ranges.find(start).filter(|mapping| mapping.start == start)?;
    let range = mapping.start..mapping.end;
    let is_right = matches!(mapping.content, Content::Zeros)
        && !mapping.is_sealed
        && mapping.allows(READ | WRITE)
        && (start | mapping.len()).is_multiple_of(HUGE_PAGE)
        && mapping.len() <= MOST_JOINED.min(len);
    is_right.then_some(())?;
    let is_own = |value: u64| value & (PRESENT | HUGE) == PRESENT && !frames::has_others(value & ADDRESS);
    let own = tables::pages(root, range.clone()).filter(|(_, entry)| is_own(entry.load(Relaxed)));
    (own.count() as u64 == mapping.len() / PAGE).then_some(())?;
    for (address, entry) in tables::pages(root, range.clone()) {
        entry.fetch_and(!WRITABLE, AcqRel);
        tables::forget(address);
    }
    others_forget(process).then_some(())?;
    let mut joined = 0;
    let mut tables_before = [0; (MOST_JOINED / HUGE_PAGE) as usize];
    for (start, place) in range.clone().step_by(HUGE_PAGE as usize).zip(&mut tables_before) {
        let Some(before) = join_run(root, start) else { break };
        *place = before;
        joined += HUGE_PAGE;
    }
    let end = start + joined;
    if others_forget(process) {
        tables_before.iter().filter(|&&table| table != 0).for_each(|&table| tables::release_with_pages(table));
    }
    if joined > 0 && space.ranges.split_around(&(start..end)).is_ok() {
        let joined = space.ranges.within_mut(&(start..end));
        joined.iter_mut().for_each(|mapping| mapping.content = Content::HugeZeros);
    }
    Some(joined / PAGE)
}

fn move_pages(process: Process, from: Range<u64>, to: u64) -> Option<()> {
    let root = root_of(process);
    let inside = (from.start..from.end).step_by(HUGE_PAGE as usize).map(|address| address | PAGE);
    inside.chain([from.end]).try_for_each(|address| tables::split_at(root, address))?;
    for (address, entry) in tables::pages(root, from.clone()) {
        tables::store(root, to + (address - from.start), entry.load(Relaxed))?;
        entry.store(0, Release);
        tables::forget(address);
    }
    Some(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Where {
    Here,
    Anywhere,
    At(u64),
}

#[derive(Debug, PartialEq, Eq)]
pub enum NotResized {
    Wrong,
    NotThere,
    NoRoom,
}

pub fn resize(
    process: Process,
    start: u64,
    old_len: u64,
    new_len: u64,
    to: Where,
) -> core::result::Result<u64, NotResized> {
    use NotResized::*;
    let whole = |len| whole_pages(len).ok_or(Wrong);
    let (old_len, new_len) = (whole(old_len)?, whole(new_len)?);
    let end = |start: u64, len| start.checked_add(len).filter(|_| start.is_multiple_of(PAGE)).ok_or(Wrong);
    let (mut old, new_end) = (start..end(start, old_len)?, end(start, new_len)?);
    if let Where::At(to) = to {
        let new = to..end(to, new_len)?;
        if new.start < old.end && old.start < new.end {
            return Err(Wrong);
        }
    }
    let mut space = space(process);
    let mapping = space.ranges.find(start).filter(|mapping| old.end <= mapping.end).ok_or(NotThere)?.clone();
    let is_fixed = mapping.is_sealed || mapping.is_watched || mapping.is_locked;
    if is_fixed || matches!(mapping.content, Content::File { filled: Some(_), .. } | Content::HugeZeros) {
        return Err(NoRoom);
    }
    if new_end < old.end {
        space.unmap(process, &(new_end..old.end)).map_err(|_| NoRoom)?;
        old.end = new_end;
    }
    let is_long_enough = new_end <= old.end;
    if is_long_enough && !matches!(to, Where::At(_)) {
        return Ok(start);
    }
    space.may_grow(process, new_len.saturating_sub(old_len)).then_some(()).ok_or(NoRoom)?;
    let ends_with_its_mapping = old.end == mapping.end && new_end <= Layout::of(process).area.end;
    match to {
        Where::Here | Where::Anywhere if ends_with_its_mapping && space.ranges.grow(mapping.start, new_end).is_ok() => {
            Ok(start)
        }
        Where::Here => Err(NoRoom),
        Where::Anywhere => space.move_to(process, &old, map::ANYWHERE, new_len).ok_or(NoRoom),
        Where::At(to) => space.move_to(process, &old, map::At::Exactly(to), new_len).ok_or(NoRoom),
    }
}

impl Space {
    fn move_to(&mut self, process: Process, old: &Range<u64>, to: map::At, new_len: u64) -> Option<u64> {
        self.ranges.split_around(old).ok()?;
        let mapping = self.ranges.find(old.start)?.clone();
        let new = self.map(process, to, new_len, mapping.content, |new| {
            (new.access, new.is_shared, new.may_be_written) =
                (mapping.access, mapping.is_shared, mapping.may_be_written);
        })?;
        if move_pages(process, old.clone(), new).is_none() {
            // There was room for the pages before, so they can all go back.
            move_pages(process, new..new + (old.end - old.start), old.start)?;
            let _ = self.unmap(process, &(new..new + new_len));
            return None;
        }
        others_forget(process);
        let _ = self.unmap(process, old);
        Some(new)
    }
}
