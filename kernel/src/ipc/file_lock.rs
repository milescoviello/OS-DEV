use core::ffi::{c_int, c_long};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use alloc::vec::Vec;

use crate::files::Path;
use crate::lock::Lock;
use crate::log;
use crate::task::Task;
use crate::wait::{Waiters, wait};

const FILES: usize = 256;
const RANGES: usize = 256;

const SHARED: c_int = 1;
const EXCLUSIVE: c_int = 2;
const DO_NOT_WAIT: c_int = 4;
const UNLOCK: c_int = 8;

const WRITE_RANGE: c_int = 1;
const UNLOCK_RANGE: c_int = 2;

/// The number of a process for the programs of this system. For Linux programs the lock belongs to the opening of the file,
/// so that a child that has it too can go without giving it up.
pub type Owner = i64;

struct FileLock {
    path: Path,
    owner: Owner,
    kind: c_int,
}

#[derive(Clone, Copy)]
pub struct Range {
    pub start: c_long,
    pub len: c_long,
}

struct RangeLock {
    path: Path,
    owner: c_int,
    kind: c_int,
    range: Range,
}

/// A new lock takes the first free place, so the lists stay in the order that `/proc` always showed.
struct Slots<T>(Vec<Option<T>>);

impl<T> Slots<T> {
    fn iter(&self) -> impl Iterator<Item = &T> {
        self.0.iter().flatten()
    }

    fn put(&mut self, most: usize, value: T) -> bool {
        if let Some(free) = self.0.iter_mut().find(|slot| slot.is_none()) {
            *free = Some(value);
            return true;
        }
        let has_room = self.0.len() < most && self.0.try_reserve(1).is_ok();
        if has_room {
            self.0.push(Some(value));
        }
        has_room
    }

    fn remove(&mut self, is_unwanted: impl Fn(&T) -> bool) -> bool {
        let unwanted = self.0.iter_mut().filter(|slot| slot.as_ref().is_some_and(&is_unwanted));
        unwanted.map(|slot| *slot = None).count() > 0
    }
}

struct Locks {
    files: Slots<FileLock>,
    ranges: Slots<RangeLock>,
    waiting: Waiters,
}

static ALL: Lock<Locks> =
    Lock::new(Locks { files: Slots(Vec::new()), ranges: Slots(Vec::new()), waiting: Waiters::new() });

impl Range {
    /// A length of zero reaches to the end of the file, however long it gets.
    fn end(self) -> c_long {
        if self.len <= 0 { c_long::MAX } else { self.start.saturating_add(self.len) }
    }

    fn overlaps(self, other: Self) -> bool {
        self.start < other.end() && other.start < self.end()
    }
}

impl Locks {
    fn conflict(&self, path: &Path, owner: c_int, kind: c_int, range: Range) -> Option<&RangeLock> {
        self.ranges.iter().find(|lock| {
            lock.owner != owner
                && (kind == WRITE_RANGE || lock.kind == WRITE_RANGE)
                && lock.range.overlaps(range)
                && lock.path == *path
        })
    }
}

pub fn forget(task: *mut Task) {
    ALL.lock().waiting.forget(task);
}

fn whole(path: &[u8]) -> Option<Path> {
    Path::new(&[path]).ok().filter(|path| !path.is_empty())
}

pub fn owner_of_opening(id: u64) -> Owner {
    -id.cast_signed()
}

pub fn lock_file(path: &[u8], owner: Owner, operation: c_int) -> bool {
    let (Some(path), kind) = (whole(path), operation & !DO_NOT_WAIT) else { return false };
    if kind == UNLOCK {
        let mut all = ALL.lock();
        all.files.remove(|lock| lock.owner == owner && lock.path == path);
        all.waiting.wake();
        return true;
    }
    if kind != SHARED && kind != EXCLUSIVE {
        return false;
    }
    wait(&ALL, |all| {
        all.waiting.leave();
        let of_others = |lock: &FileLock| lock.owner != owner && lock.path == path;
        let is_taken = all.files.iter().any(|lock| (kind == EXCLUSIVE || lock.kind == EXCLUSIVE) && of_others(lock));
        if !is_taken {
            return Some(
                match all.files.0.iter_mut().flatten().find(|lock| lock.owner == owner && lock.path == path) {
                    Some(own) => {
                        own.kind = kind;
                        true
                    }
                    None => all.files.put(FILES, FileLock { path: path.clone(), owner, kind }),
                },
            );
        }
        if operation & DO_NOT_WAIT != 0 {
            return Some(false);
        }
        all.waiting.join();
        None
    })
}

pub fn lock_range(path: &[u8], owner: c_int, kind: c_int, range: Range, waits: bool) -> bool {
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    let Some(path) = whole(path) else { return false };
    let mut is_full = false;
    let is_locked = wait(&ALL, |all| {
        all.waiting.leave();
        if kind != UNLOCK_RANGE && all.conflict(&path, owner, kind, range).is_some() {
            if !waits {
                return Some(false);
            }
            all.waiting.join();
            return None;
        }
        all.ranges.remove(|lock| lock.owner == owner && lock.range.overlaps(range) && lock.path == path);
        if kind == UNLOCK_RANGE {
            all.waiting.wake();
            return Some(true);
        }
        is_full = !all.ranges.put(RANGES, RangeLock { path: path.clone(), owner, kind, range });
        Some(!is_full)
    });
    if is_full && !IS_REPORTED.swap(true, Relaxed) {
        log!(
            "[flock] the record-lock table is FULL ({RANGES} entries) -- refusing a lock on \"{path}\"; this is NOT a \
             conflict with another holder"
        );
    }
    is_locked
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let all = ALL.lock();
    writeln!(out, "  OWNER  TYPE  PATH")?;
    for lock in all.files.iter() {
        let kind = if lock.kind == EXCLUSIVE { "EX" } else { "SH" };
        writeln!(out, "  {}   {kind}   {}", lock.owner, lock.path)?;
    }
    if all.files.iter().next().is_none() {
        writeln!(out, "  (no locks held)")?;
    }
    Ok(())
}

pub fn find_conflict(path: &[u8], owner: c_int, kind: c_int, range: Range) -> Option<(c_int, c_int, Range)> {
    let path = whole(path)?;
    let all = ALL.lock();
    all.conflict(&path, owner, kind, range).map(|lock| (lock.owner, lock.kind, lock.range))
}

/// A process gives up its ranges with the first descriptor of a file that it closes, even if it has another one.
pub fn end_ranges(path: &[u8], owner: c_int) {
    let mut all = ALL.lock();
    if all.ranges.remove(|lock| lock.owner == owner && lock.path.bytes() == path) {
        all.waiting.wake();
    }
}

pub fn end_opening(id: u64) {
    let mut all = ALL.lock();
    if all.files.remove(|lock| lock.owner == owner_of_opening(id)) {
        all.waiting.wake();
    }
}

pub fn flock_release_pid(owner: c_int) {
    let mut all = ALL.lock();
    let had_file = all.files.remove(|lock| lock.owner == owner.into());
    let had_range = all.ranges.remove(|lock| lock.owner == owner);
    if had_file || had_range {
        all.waiting.wake();
    }
}
