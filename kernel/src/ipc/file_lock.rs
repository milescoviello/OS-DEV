use core::ffi::{c_int, c_long};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use alloc::vec::Vec;

use crate::files::Path;
use crate::lock::Lock;
use crate::log;
use crate::task::{self, Task};
use crate::wait::{Wait, Waiters, wait_until_signal};

const FILES: usize = 256;
const RANGES: usize = 4096;

const SHARED: c_int = 1;
const EXCLUSIVE: c_int = 2;
const DO_NOT_WAIT: c_int = 4;
const UNLOCK: c_int = 8;

pub const READ_RANGE: c_int = 0;
pub const WRITE_RANGE: c_int = 1;
pub const UNLOCK_RANGE: c_int = 2;

/// Pipes, terminals and the like have no path, but a program shares them with others through one opening.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place<'a> {
    File(&'a [u8]),
    Opening(u64),
}

#[derive(Clone, PartialEq, Eq)]
enum OwnPlace {
    File(Path),
    Opening(u64),
}

/// A lock of an opening stays while any process has the descriptor, so a child can go without giving it up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Owner {
    Process(c_int),
    Opening(u64),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    Taken,
    NoRoom,
    Interrupted,
    WaitsForItself,
    NoRange,
}

struct FileLock {
    place: OwnPlace,
    owner: Owner,
    kind: c_int,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Range {
    pub start: c_long,
    pub len: c_long,
}

struct RangeLock {
    place: OwnPlace,
    owner: Owner,
    kind: c_int,
    start: c_long,
    end: c_long,
}

struct WaitFor {
    task: usize,
    owner: Owner,
    holder: Owner,
}

/// A new lock takes the first free place, so the list stays in the order that `/proc` always showed.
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
    ranges: Vec<RangeLock>,
    blocked: Vec<WaitFor>,
    waiting: Waiters,
}

static ALL: Lock<Locks> =
    Lock::new(Locks { files: Slots(Vec::new()), ranges: Vec::new(), blocked: Vec::new(), waiting: Waiters::new() });

impl OwnPlace {
    fn new(place: Place) -> Option<Self> {
        match place {
            Place::File(path) => Path::new(&[path]).ok().filter(|path| !path.is_empty()).map(Self::File),
            Place::Opening(id) => Some(Self::Opening(id)),
        }
    }

    fn is(&self, place: Place) -> bool {
        match self {
            Self::File(path) => place == Place::File(path.bytes()),
            Self::Opening(id) => place == Place::Opening(*id),
        }
    }
}

impl fmt::Display for OwnPlace {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::File(path) => write!(out, "{path}"),
            Self::Opening(id) => write!(out, "[{id}]"),
        }
    }
}

impl fmt::Display for Owner {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Process(id) => write!(out, "{id}"),
            Self::Opening(id) => write!(out, "-{id}"),
        }
    }
}

impl Range {
    /// A length of zero reaches to the end of the file, however long it gets, and a negative one ends at the start.
    fn ends(self) -> Option<(c_long, c_long)> {
        let ends = match self.len {
            0 => (self.start, c_long::MAX),
            1.. => (self.start, self.start.saturating_add(self.len)),
            _ => (self.start.checked_add(self.len)?, self.start),
        };
        (ends.0 >= 0).then_some(ends)
    }
}

impl RangeLock {
    fn is_of(&self, place: &OwnPlace, owner: Owner) -> bool {
        self.owner == owner && self.place == *place
    }

    fn overlaps(&self, start: c_long, end: c_long) -> bool {
        self.start < end && start < self.end
    }

    fn range(&self) -> Range {
        Range { start: self.start, len: if self.end == c_long::MAX { 0 } else { self.end - self.start } }
    }
}

impl Locks {
    fn conflict(&self, wanted: &RangeLock) -> Option<&RangeLock> {
        let conflicts = self.ranges.iter().filter(|lock| {
            lock.owner != wanted.owner
                && (wanted.kind == WRITE_RANGE || lock.kind == WRITE_RANGE)
                && lock.overlaps(wanted.start, wanted.end)
                && lock.place == wanted.place
        });
        conflicts.min_by_key(|lock| lock.start)
    }

    fn set(&mut self, mut wanted: RangeLock) -> Result<(), Refusal> {
        const MOST_PIECES: usize = 2;
        const MOST_NEW: usize = MOST_PIECES + 1;
        if self.ranges.len() + MOST_NEW > RANGES || self.ranges.try_reserve(MOST_NEW).is_err() {
            return Err(Refusal::NoRoom);
        }
        let (start, end) = (wanted.start, wanted.end);
        let is_joined = |lock: &RangeLock| lock.kind == wanted.kind && lock.start <= end && start <= lock.end;
        let joined = self.ranges.iter().filter(|lock| lock.is_of(&wanted.place, wanted.owner) && is_joined(lock));
        (wanted.start, wanted.end) =
            joined.fold((start, end), |(start, end), lock| (start.min(lock.start), end.max(lock.end)));
        let mut pieces = [const { None }; MOST_PIECES];
        self.ranges.retain(|lock| {
            if !lock.is_of(&wanted.place, wanted.owner) || !lock.overlaps(wanted.start, wanted.end) {
                return true;
            }
            let piece = |start, end| RangeLock { place: lock.place.clone(), start, end, ..*lock };
            if lock.start < wanted.start {
                pieces[0] = Some(piece(lock.start, wanted.start));
            }
            if lock.end > wanted.end {
                pieces[1] = Some(piece(wanted.end, lock.end));
            }
            false
        });
        self.ranges.extend(pieces.into_iter().flatten());
        if wanted.kind != UNLOCK_RANGE {
            self.ranges.push(wanted);
        }
        self.waiting.wake();
        Ok(())
    }

    fn stop_waiting(&mut self) {
        let task = task::current().addr();
        self.waiting.leave();
        self.blocked.retain(|wait| wait.task != task);
    }

    /// Two that wait for each other would do so for ever, which Linux only looks for among processes.
    fn waits_for_itself(&self, owner: Owner, holder: Owner) -> bool {
        let mut next = Some(holder);
        for _ in 0..=self.blocked.len() {
            match next {
                Some(Owner::Process(_)) if next == Some(owner) => return true,
                Some(holder) => next = self.blocked.iter().find(|wait| wait.owner == holder).map(|wait| wait.holder),
                None => return false,
            }
        }
        false
    }
}

pub fn forget(task: *mut Task) {
    let mut all = ALL.lock();
    all.waiting.forget(task);
    all.blocked.retain(|wait| wait.task != task.addr());
}

pub fn lock_file(place: Place, owner: Owner, operation: c_int) -> Result<(), Refusal> {
    let (place, kind) = (OwnPlace::new(place).ok_or(Refusal::NoRoom)?, operation & !DO_NOT_WAIT);
    if kind == UNLOCK {
        let mut all = ALL.lock();
        all.files.remove(|lock| lock.owner == owner && lock.place == place);
        all.waiting.wake();
        return Ok(());
    }
    let result = wait_until_signal(&ALL, |all, wait| {
        all.waiting.leave();
        let of_others = |lock: &FileLock| lock.owner != owner && lock.place == place;
        let is_taken = all.files.iter().any(|lock| (kind == EXCLUSIVE || lock.kind == EXCLUSIVE) && of_others(lock));
        if is_taken {
            if operation & DO_NOT_WAIT != 0 {
                return Some(Err(Refusal::Taken));
            }
            all.waiting.join_if(wait);
            return None;
        }
        if let Some(own) = all.files.0.iter_mut().flatten().find(|lock| lock.owner == owner && lock.place == place) {
            own.kind = kind;
            all.waiting.wake();
            return Some(Ok(()));
        }
        let is_kept = all.files.put(FILES, FileLock { place: place.clone(), owner, kind });
        Some(is_kept.then_some(()).ok_or(Refusal::NoRoom))
    });
    result.unwrap_or(Err(Refusal::Interrupted))
}

pub fn is_whole_lock(operation: c_int) -> bool {
    matches!(operation & !DO_NOT_WAIT, SHARED | EXCLUSIVE | UNLOCK)
}

pub fn lock_range(place: Place, owner: Owner, kind: c_int, range: Range, waits: bool) -> Result<(), Refusal> {
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    let place = OwnPlace::new(place).ok_or(Refusal::NoRoom)?;
    let (start, end) = range.ends().ok_or(Refusal::NoRange)?;
    let result = wait_until_signal(&ALL, |all, wait| {
        all.stop_waiting();
        let wanted = RangeLock { place: place.clone(), owner, kind, start, end };
        let holder = if kind == UNLOCK_RANGE { None } else { all.conflict(&wanted).map(|lock| lock.owner) };
        let Some(holder) = holder else { return Some(all.set(wanted)) };
        if !waits {
            return Some(Err(Refusal::Taken));
        }
        if all.waits_for_itself(owner, holder) {
            return Some(Err(Refusal::WaitsForItself));
        }
        if wait == Wait::Join {
            all.waiting.join();
            if all.blocked.try_reserve(1).is_ok() {
                all.blocked.push(WaitFor { task: task::current().addr(), owner, holder });
            }
        }
        None
    });
    if result == Some(Err(Refusal::NoRoom)) && !IS_REPORTED.swap(true, Relaxed) {
        log!(
            "[flock] the record-lock table is FULL ({RANGES} entries) -- refusing a lock on \"{place}\"; this is NOT a \
             conflict with another holder"
        );
    }
    result.unwrap_or(Err(Refusal::Interrupted))
}

pub struct Shown {
    pub path: Option<Path>,
    pub owner: Owner,
    pub is_for_writing: bool,
    pub range: Option<(c_long, c_long)>,
}

pub fn all() -> Vec<Shown> {
    let path = |place: &OwnPlace| if let OwnPlace::File(path) = place { Some(path.clone()) } else { None };
    let mut shown = Vec::new();
    let all = ALL.lock();
    if shown.try_reserve(all.files.0.len() + all.ranges.len()).is_err() {
        return shown;
    }
    shown.extend(all.files.iter().map(|lock| Shown {
        path: path(&lock.place),
        owner: lock.owner,
        is_for_writing: lock.kind == EXCLUSIVE,
        range: None,
    }));
    shown.extend(all.ranges.iter().map(|lock| Shown {
        path: path(&lock.place),
        owner: lock.owner,
        is_for_writing: lock.kind == WRITE_RANGE,
        range: Some((lock.start, lock.end)),
    }));
    shown
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let all = ALL.lock();
    writeln!(out, "  OWNER  TYPE  PATH")?;
    for lock in all.files.iter() {
        let kind = if lock.kind == EXCLUSIVE { "EX" } else { "SH" };
        writeln!(out, "  {}   {kind}   {}", lock.owner, lock.place)?;
    }
    if all.files.iter().next().is_none() {
        writeln!(out, "  (no locks held)")?;
    }
    Ok(())
}

pub fn find_conflict(place: Place, owner: Owner, kind: c_int, range: Range) -> Option<(Owner, c_int, Range)> {
    let (place, (start, end)) = (OwnPlace::new(place)?, range.ends()?);
    let all = ALL.lock();
    all.conflict(&RangeLock { place, owner, kind, start, end }).map(|lock| (lock.owner, lock.kind, lock.range()))
}

impl Locks {
    fn end_ranges_that(&mut self, is_over: impl Fn(&RangeLock) -> bool) {
        let before = self.ranges.len();
        self.ranges.retain(|lock| !is_over(lock));
        if self.ranges.len() < before {
            self.waiting.wake();
        }
    }
}

/// A process gives up its ranges with the first descriptor of a file that it closes, even if it has another one.
pub fn end_ranges(place: Place, process: c_int) {
    ALL.lock().end_ranges_that(|lock| lock.owner == Owner::Process(process) && lock.place.is(place));
}

fn end_all_of(owner: Owner) {
    let mut all = ALL.lock();
    all.end_ranges_that(|lock| lock.owner == owner);
    if all.files.remove(|lock| lock.owner == owner) {
        all.waiting.wake();
    }
}

pub fn end_opening(id: u64) {
    end_all_of(Owner::Opening(id));
}

pub fn flock_release_pid(process: c_int) {
    end_all_of(Owner::Process(process));
}
