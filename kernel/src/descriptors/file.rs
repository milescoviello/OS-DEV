use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::{c_int, c_long};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicI64, Ordering::Relaxed};

use super::kinds::{Caller, FAILED, File, NoCount, Refusal, Step};
use crate::files::open_path::OpenPath;
use crate::files::{self, Error, Status, binds, records, shared_pages, watch};
use crate::lock::Lock;
use crate::processes::Process;
use crate::processes::limits::{self, Limit};
use crate::signals::{self, FILE_TOO_LARGE};
use crate::{log, memory_files, storage};

const LARGEST_REWRITTEN: u64 = 1 << 20;

const FROM_HERE: c_int = 1;
const FROM_THE_END: c_int = 2;
const TO_DATA: c_int = 3;
const TO_HOLE: c_int = 4;

struct Position(AtomicI64);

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
    fn at(&self) -> Option<u64> {
        u64::try_from(self.0.load(Relaxed)).ok()
    }

    fn go_to(&self, at: u64) {
        self.0.store(at.cast_signed(), Relaxed);
    }
}

impl RegularFile {
    pub fn new(path: OpenPath, at: u64, access: Access) -> Self {
        Self {
            path: Arc::new(path),
            at: Position(AtomicI64::new(at.cast_signed())),
            access,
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
        self.access
    }

    pub fn path(&self) -> &Arc<OpenPath> {
        &self.path
    }

    fn status(&self) -> Option<Status> {
        files::status(self.path.bytes(), true).ok().map(|(status, _)| status)
    }

    pub fn read_at(&self, at: u64, out: &mut [u8]) -> Option<usize> {
        shared_pages::read_at(self.path.bytes(), at, out).ok()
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
        shared_pages::write(self.path.bytes(), &whole).ok()?;
        Some(data.len())
    }

    pub fn write_at(&self, process: Process, at: u64, data: &[u8]) -> Result<usize, Refusal> {
        if !self.access.may_write {
            return Err(Refusal::Failed);
        }
        if at.saturating_add(data.len() as u64) > limits::get(process, Limit::FileSize) {
            signals::send_or_end(process, FILE_TOO_LARGE);
            return Err(Refusal::Failed);
        }
        let len = match shared_pages::write_at(self.path.bytes(), at, data) {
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
        shared_pages::resize(self.path.bytes(), size).ok()?;
        self.tell(watch::WRITTEN);
        Some(())
    }

    fn read_here(&self, out: &mut [u8]) -> Result<usize, Refusal> {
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
        let end = if self.access.appends { self.size() } else { None };
        let at = end.or_else(|| self.at.at()).ok_or(Refusal::Failed)?;
        let len = self.write_at(process, at, data)?;
        self.at.go_to(at + len as u64);
        Ok(len)
    }
}

impl Seek for RegularFile {
    fn position(&self) -> &AtomicI64 {
        &self.at.0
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
        write!(out, "file {} @{}", self.path.name().bytes().escape_ascii(), self.at.0.load(Relaxed))
    }
}

impl MemoryFile {
    pub fn new(file: memory_files::File) -> Self {
        Self { file: memory_files::Shared::from_owned(file), at: Position(AtomicI64::new(0)) }
    }

    pub fn file(&self) -> memory_files::File {
        self.file.file()
    }
}

impl Seek for MemoryFile {
    fn position(&self) -> &AtomicI64 {
        &self.at.0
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
        let Some(at) = self.at.at() else { return FAILED };
        let len = self.file().read(at, out);
        self.at.go_to(at + len as u64);
        Step::Done(Ok(len))
    }

    fn write(&self, _: Caller, data: &[u8]) -> Step {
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
        write!(out, "memory file {} @{}", self.file().index(), self.at.0.load(Relaxed))
    }
}

pub fn set_times(path: &[u8], read: c_long, modified: c_long) -> Option<()> {
    const NOW: c_long = -1;
    let now = c_long::from(crate::timer::clock_chip::seconds());
    let [read, modified] = [read, modified].map(|time| if time == NOW { now } else { time });
    files::set_times(path, u32::try_from(read).ok(), u32::try_from(modified).ok()).ok()
}
