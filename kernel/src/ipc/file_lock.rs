use core::ffi::{c_char, c_int, c_long};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use alloc::vec::Vec;
use capi::export;

use super::{Name, bytes};
use crate::lock::Lock;
use crate::log;
use crate::task::Task;
use crate::wait::{Waiters, wait};

const FILES: usize = 32;
const RANGES: usize = 256;

const SHARED: c_int = 1;
const EXCLUSIVE: c_int = 2;
const DO_NOT_WAIT: c_int = 4;
const UNLOCK: c_int = 8;

const WRITE_RANGE: c_int = 1;
const UNLOCK_RANGE: c_int = 2;

type Path = Name<255>;

struct FileLock {
    path: Path,
    owner: c_int,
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

pub fn lock_file(path: &[u8], owner: c_int, operation: c_int) -> bool {
    let (Some(path), kind) = (Path::cut(path), operation & !DO_NOT_WAIT) else { return false };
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
                    None => all.files.put(FILES, FileLock { path, owner, kind }),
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
    let Some(path) = Path::cut(path) else { return false };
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
        is_full = !all.ranges.put(RANGES, RangeLock { path, owner, kind, range });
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

fn status(is_done: bool) -> c_int {
    if is_done { 0 } else { -1 }
}

pub fn find_conflict(path: &[u8], owner: c_int, kind: c_int, range: Range) -> Option<(c_int, c_int, Range)> {
    let path = Path::cut(path)?;
    let all = ALL.lock();
    all.conflict(&path, owner, kind, range).map(|lock| (lock.owner, lock.kind, lock.range))
}

pub fn flock_release_pid(owner: c_int) {
    let mut all = ALL.lock();
    let had_file = all.files.remove(|lock| lock.owner == owner);
    let had_range = all.ranges.remove(|lock| lock.owner == owner);
    if had_file || had_range {
        all.waiting.wake();
    }
}

export! {
    unsafe fn flock_op(path: *const c_char, owner: c_int, operation: c_int) -> c_int {
        status(lock_file(bytes(path), owner, operation))
    }
    unsafe fn rlock_set(
        path: *const c_char, owner: c_int, kind: c_int, start: c_long, len: c_long, waits: c_int,
    ) -> c_int {
        status(lock_range(bytes(path), owner, kind, Range { start, len }, waits != 0))
    }
    unsafe fn rlock_get(
        path: *const c_char, owner: c_int, kind: c_int, start: c_long, len: c_long, out_owner: *mut c_int,
        out_kind: *mut c_int, out_start: *mut c_long, out_len: *mut c_long,
    ) -> c_int {
        let Some(path) = Path::cut(bytes(path)) else { return 0 };
        let all = ALL.lock();
        let Some(lock) = all.conflict(&path, owner, kind, Range { start, len }) else { return 0 };
        out_owner.write(lock.owner);
        out_kind.write(lock.kind);
        out_start.write(lock.range.start);
        out_len.write(lock.range.len);
        1
    }
}
