use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::{c_int, c_long};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicI64, Ordering::Relaxed};

use super::kinds::{Caller, FAILED, File, NoCount, Refusal, Step};
use crate::files::open_path::OpenPath;
use crate::files::{self, Error, Status, Time, binds, records, watch};
use crate::lock::{Lock, TaskLock};
use crate::processes::Process;
use crate::processes::limits::{self, Limit};
use crate::signals::{self, FILE_TOO_LARGE};
use crate::timer::clock_chip;
use crate::{log, memory_files, storage};

const LARGEST_REWRITTEN: u64 = 1 << 20;

const FROM_HERE: c_int = 1;
const FROM_THE_END: c_int = 2;
const TO_DATA: c_int = 3;
const TO_HOLE: c_int = 4;

struct Position {
    at: AtomicI64,
    /// Processes that share an opening, as a shell and its programs do, must not read or write the same place twice.
    turn: TaskLock<()>,
}

/// Every opening has a position of its own, so what comes to the end of a file needs a lock for the file. Files can share
/// one, which costs them only time.
static APPENDS: [TaskLock<()>; 64] = [const { TaskLock::new(()) }; 64];

#[derive(Clone, Copy)]
pub struct Access {
    pub may_read: bool,
    pub may_write: bool,
    pub appends: bool,
    pub is_flushed: bool,
    pub is_link_itself: bool,
}

pub struct RegularFile {
    path: Arc<OpenPath>,
    at: Position,
    access: Access,
    appends: AtomicBool,
    listing: Lock<Vec<u8>>,
    /// Nobody hears of a descriptor that only stands for a path.
    told: Option<Told>,
}

#[derive(Clone, Copy)]
struct Told {
    is_directory: bool,
}

pub struct MemoryFile {
    file: memory_files::Shared,
    at: Position,
}

pub trait Seek {
    fn position(&self) -> &AtomicI64;
    fn size(&self) -> Option<u64>;
    fn find(&self, from: u64, wants_hole: bool) -> Option<u64>;

    fn seek(&self, offset: i64, from: c_int) -> Option<i64> {
        let to = match from {
            TO_DATA | TO_HOLE => self.find(u64::try_from(offset).ok()?, from == TO_HOLE)?.cast_signed(),
            FROM_HERE => self.position().load(Relaxed).checked_add(offset)?,
            FROM_THE_END => self.size()?.checked_add_signed(offset)?.cast_signed(),
            _ => offset,
        };
        (to >= 0).then(|| self.position().store(to, Relaxed))?;
        Some(to)
    }

    fn unread_after_position(&self) -> Option<usize> {
        let at = u64::try_from(self.position().load(Relaxed)).ok()?;
        Some(self.size()?.saturating_sub(at) as usize)
    }
}

impl Position {
    fn new(at: u64) -> Self {
        Self { at: AtomicI64::new(at.cast_signed()), turn: TaskLock::new(()) }
    }

    fn at(&self) -> Option<u64> {
        u64::try_from(self.at.load(Relaxed)).ok()
    }

    fn go_to(&self, at: u64) {
        self.at.store(at.cast_signed(), Relaxed);
    }
}

impl RegularFile {
    pub fn new(path: OpenPath, at: u64, access: Access) -> Self {
        Self {
            path: Arc::new(path),
            at: Position::new(at),
            access,
            appends: AtomicBool::new(access.appends),
            listing: Lock::new(Vec::new()),
            told: None,
        }
    }

    pub fn tells_watchers(mut self, is_directory: bool) -> Self {
        self.told = Some(Told { is_directory });
        self.tell(watch::OPENED);
        self
    }

    fn tell(&self, mask: u32) {
        let Some(Told { is_directory }) = self.told.filter(|_| watch::is_wanted(mask)) else { return };
        if let Ok(name) = binds::resolve(self.path.name().bytes()) {
            watch::tell(mask | if is_directory { watch::IS_DIRECTORY } else { 0 }, name.bytes());
        }
    }

    pub fn access(&self) -> Access {
        Access { appends: self.appends(), ..self.access }
    }

    fn appends(&self) -> bool {
        self.appends.load(Relaxed)
    }

    pub fn append_from_now_on(&self, appends: bool) {
        self.appends.store(appends, Relaxed);
    }

    pub fn path(&self) -> &Arc<OpenPath> {
        &self.path
    }

    pub fn status(&self) -> Option<Status> {
        files::status(self.path.bytes(), true).ok().map(|(status, _)| status)
    }

    pub fn read_at(&self, at: u64, out: &mut [u8]) -> Option<usize> {
        files::read_at(self.path.bytes(), at, out).ok()
    }

    pub fn next_records(&self, room: usize) -> Option<Vec<u8>> {
        let at = self.at.at()?;
        let mut all = core::mem::take(&mut *self.listing.lock());
        if at == 0 || all.is_empty() {
            all = records::all_for_linux(self.path.bytes()).ok()?;
        }
        let (part, count) = records::part_that_fits(&all, at, room);
        let is_last = part.end == all.len();
        let mut found = Vec::new();
        found.try_reserve_exact(part.len()).ok()?;
        found.extend_from_slice(&all[part]);
        self.at.go_to(at + count);
        if !is_last {
            *self.listing.lock() = all;
        }
        Some(found)
    }

    /// For the file systems that only write whole files.
    fn rewrite(&self, at: u64, data: &[u8]) -> Option<usize> {
        let end = at.checked_add(data.len() as u64).filter(|&end| end <= LARGEST_REWRITTEN)?;
        let size = self.size().unwrap_or(0).max(end) as usize;
        let mut whole = Vec::new();
        whole.try_reserve_exact(size).ok()?;
        whole.resize(size, 0);
        let len = self.read_at(0, &mut whole).unwrap_or(0);
        whole[len..].fill(0);
        whole[at as usize..end as usize].copy_from_slice(data);
        files::write(self.path.bytes(), &whole).ok()?;
        Some(data.len())
    }

    fn append(&self, process: Process, data: &[u8]) -> Result<(u64, usize), Refusal> {
        let hash =
            self.path.bytes().iter().fold(0_usize, |hash, &byte| hash.wrapping_mul(31).wrapping_add(byte.into()));
        let _turn = APPENDS[hash % APPENDS.len()].lock();
        let at = self.size().ok_or(Refusal::Failed)?;
        Ok((at, self.write_there(process, at, data)?))
    }

    /// Linux appends whatever the place is, and POSIX does not.
    pub fn write_at(&self, process: Process, at: u64, data: &[u8]) -> Result<usize, Refusal> {
        if self.appends() {
            self.append(process, data).map(|(_, len)| len)
        } else {
            self.write_there(process, at, data)
        }
    }

    fn write_there(&self, process: Process, at: u64, data: &[u8]) -> Result<usize, Refusal> {
        if !self.access.may_write {
            return Err(Refusal::Failed);
        }
        if at.saturating_add(data.len() as u64) > limits::get(process, Limit::FileSize) {
            signals::send_or_end(process, FILE_TOO_LARGE);
            return Err(Refusal::Failed);
        }
        let len = match files::write_at(self.path.bytes(), at, data) {
            Err(Error::Unsupported) => self.rewrite(at, data).ok_or(Refusal::Failed),
            Err(Error::Full) => Err(Refusal::IsFull),
            written => written.map_err(|_| Refusal::Failed),
        }?;
        if len > 0 {
            self.tell(watch::WRITTEN);
        }
        if self.access.is_flushed && !storage::flush_all() { Err(Refusal::Failed) } else { Ok(len) }
    }

    pub fn resize(&self, size: u64) -> Option<()> {
        files::resize(self.path.bytes(), size).ok()?;
        self.tell(watch::WRITTEN);
        Some(())
    }

    fn read_here(&self, out: &mut [u8]) -> Result<usize, Refusal> {
        let _turn = self.at.turn.lock();
        let at = self.at.at().filter(|_| self.access.may_read).ok_or(Refusal::Failed)?;
        if self.status().is_some_and(|status| status.is_directory()) {
            return Err(Refusal::IsDirectory);
        }
        let Some(len) = self.read_at(at, out) else {
            log!(
                "[app] reading {} bytes at {at} of an open file failed: {}",
                out.len(),
                self.path.name().bytes().escape_ascii()
            );
            return Err(Refusal::Failed);
        };
        self.at.go_to(at + len as u64);
        if len > 0 {
            self.tell(watch::READ);
        }
        Ok(len)
    }

    fn write_here(&self, process: Process, data: &[u8]) -> Result<usize, Refusal> {
        let _turn = self.at.turn.lock();
        let (at, len) = if self.appends() {
            self.append(process, data)?
        } else {
            let at = self.at.at().ok_or(Refusal::Failed)?;
            (at, self.write_there(process, at, data)?)
        };
        self.at.go_to(at + len as u64);
        Ok(len)
    }
}

impl Seek for RegularFile {
    fn position(&self) -> &AtomicI64 {
        &self.at.at
    }

    fn size(&self) -> Option<u64> {
        self.status().map(|status| status.size)
    }

    fn find(&self, from: u64, wants_hole: bool) -> Option<u64> {
        files::seek(self.path.bytes(), from, wants_hole)
    }
}

impl Drop for RegularFile {
    fn drop(&mut self) {
        self.tell(if self.access.may_write { watch::CLOSED_AFTER_WRITING } else { watch::CLOSED });
    }
}

impl File for RegularFile {
    fn read(&self, _: Caller, out: &mut [u8]) -> Step {
        Step::Done(self.read_here(out))
    }

    fn write(&self, by: Caller, data: &[u8]) -> Step {
        Step::Done(self.write_here(by.process, data))
    }

    fn can_read(&self, _: Process) -> bool {
        true
    }

    fn can_write(&self, _: Process) -> bool {
        true
    }

    fn unread(&self, _: Process) -> Result<usize, NoCount> {
        let is_directory = self.status().is_none_or(|status| status.is_directory());
        self.unread_after_position().filter(|_| !is_directory).ok_or(NoCount::NotKept)
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "file {} @{}", self.path.name().bytes().escape_ascii(), self.at.at.load(Relaxed))
    }
}

impl MemoryFile {
    pub fn new(file: memory_files::File) -> Self {
        Self { file: memory_files::Shared::from_owned(file), at: Position::new(0) }
    }

    pub fn file(&self) -> memory_files::File {
        self.file.file()
    }
}

impl Seek for MemoryFile {
    fn position(&self) -> &AtomicI64 {
        &self.at.at
    }

    fn size(&self) -> Option<u64> {
        Some(self.file().info().size)
    }

    fn find(&self, from: u64, wants_hole: bool) -> Option<u64> {
        let size = self.file().info().size;
        (from < size).then_some(if wants_hole { size } else { from })
    }
}

impl File for MemoryFile {
    fn read(&self, _: Caller, out: &mut [u8]) -> Step {
        let _turn = self.at.turn.lock();
        let Some(at) = self.at.at() else { return FAILED };
        let len = self.file().read(at, out);
        self.at.go_to(at + len as u64);
        Step::Done(Ok(len))
    }

    fn write(&self, _: Caller, data: &[u8]) -> Step {
        let _turn = self.at.turn.lock();
        let Some(at) = self.at.at().filter(|&at| self.file().write(at, data).is_some()) else { return FAILED };
        self.at.go_to(at + data.len() as u64);
        Step::Done(Ok(data.len()))
    }

    fn is_polled(&self) -> bool {
        false
    }

    fn unread(&self, _: Process) -> Result<usize, NoCount> {
        self.unread_after_position().ok_or(NoCount::NotKept)
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "memory file {} @{}", self.file().index(), self.at.at.load(Relaxed))
    }
}

pub fn set_times(path: &[u8], read: c_long, modified: c_long) -> Option<()> {
    const NOW: c_long = -1;
    let time = |seconds| if seconds == NOW { clock_chip::time() } else { Time { seconds, ns: 0 } };
    files::set_times(path, Some(time(read)), Some(time(modified))).ok()
}
