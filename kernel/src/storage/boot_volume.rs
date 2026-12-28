use core::fmt::{self, Write};

use disk::fat::{Found, Stamp, Volume, Writer};
use disk::journal::{self, Journal};
use disk::{Disk, SECTOR};

use super::ata::Drive;
use super::memory::{Memory, loaded};
use crate::files::{self, Entry, Error, FileSystem, Kind, Path, Result, Status};
use crate::lock::{TaskGuard, TaskLock};
use crate::log;
use crate::once::Once;
use crate::timer::clock_chip;
use crate::trace;

const DRIVE: Drive = Drive::ALL[0];
const DEEPEST_IN_TREE: usize = 5;
const DEEPEST_IN_SEARCH: usize = 6;
const LONGEST_PATH: usize = 200;

/// Reading takes no lock: a program's memory can be part of a file here, so a page fault while the writer copies from it
/// reads the volume in the middle of a change.
static READER: Once<Option<Volume<Source>>> = Once::new();
static WRITER: TaskLock<Option<Writer<Source>>> = TaskLock::new(None);

#[derive(Clone, Copy)]
enum Source {
    Drive(Drive),
    Memory(Memory),
}

impl Disk for Source {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        match self {
            Self::Drive(drive) => drive.read(first, out),
            Self::Memory(memory) => memory.read(first, out),
        }
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        match self {
            Self::Drive(drive) => drive.write(first, data),
            Self::Memory(memory) => memory.write(first, data),
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        out.write_str(match self {
            Self::Drive(_) => "ATA primary master",
            Self::Memory(_) => "an image from the boot loader",
        })
    }
}

pub struct Boot;

pub static BOOT: Boot = Boot;

pub fn mount(may_use_drives: bool) -> Option<impl fmt::Display> {
    let drive = may_use_drives.then_some(Source::Drive(DRIVE));
    let is_fat = |source: &Source| Volume::open(*source, 0).is_some();
    let source = loaded().map(Source::Memory).chain(drive).find(is_fat)?;
    let volume = READER.get(|| Volume::open(source, 0)).as_ref()?;
    let (journal, _) = Journal::open(source, volume.end())?;
    *WRITER.lock() = Some(Writer::new(Volume::open(journal, 0)?));
    Some(source)
}

pub fn stop_changes() -> TaskGuard<'static, impl Sized> {
    WRITER.lock()
}

fn volume() -> Option<&'static Volume<Source>> {
    READER.done()?.as_ref()
}

/// Paths start in the directory of the running program.
fn start() -> Option<u32> {
    let root = volume()?.root();
    Some(files::boot_cluster()).filter(|&cluster| cluster != 0).or(Some(root))
}

fn find(path: &[u8]) -> Option<Found> {
    volume()?.find_from(start()?, path)
}

fn read(path: &[u8], offset: u64, out: &mut [u8]) -> Option<usize> {
    let file = find(path).filter(|found| !found.is_directory)?;
    volume()?.read_file(&file, offset, out)
}

fn change<T>(change: impl FnOnce(&mut Writer<Source>, u32) -> Option<T>) -> Option<T> {
    let start = start()?;
    change(WRITER.lock().as_mut()?, start)
}

fn write(path: &[u8], data: &[u8]) -> Option<()> {
    let stamp = Stamp::new(clock_chip::date_and_time());
    change(|writer, current| writer.write(current, path, data, stamp))
}

fn remove(path: &[u8]) -> Option<()> {
    change(|writer, current| writer.remove(current, path))
}

fn print_tree(out: &mut dyn Write, directory: u32, depth: usize) -> fmt::Result {
    let Some(volume) = volume() else { return Ok(()) };
    let mut result = Ok(());
    volume.list_directory(directory, |entry| {
        let slash = if entry.is_directory() { "/" } else { "" };
        result = writeln!(out, "{:1$}{2}{slash}", "", depth * 2, entry.name().bytes().escape_ascii()).and_then(|()| {
            let goes_deeper = entry.is_directory() && depth < DEEPEST_IN_TREE;
            if goes_deeper { print_tree(out, entry.first_cluster(), depth + 1) } else { Ok(()) }
        });
        result.is_ok()
    });
    result
}

struct Search<'a> {
    wanted: &'a [u8],
    path: [u8; LONGEST_PATH],
}

impl Search<'_> {
    fn matches(&self, name: &[u8]) -> bool {
        self.wanted.is_empty() || name.windows(self.wanted.len()).any(|part| part.eq_ignore_ascii_case(self.wanted))
    }

    fn print(&mut self, out: &mut dyn Write, directory: u32, before: usize, depth: usize) -> fmt::Result {
        let Some(volume) = volume() else { return Ok(()) };
        let mut result = Ok(());
        volume.list_directory(directory, |entry| {
            let name = entry.name();
            let len = before + 1 + name.bytes().len();
            let Some(place) = self.path.get_mut(before..len) else { return true };
            place[0] = b'/';
            place[1..].copy_from_slice(name.bytes());
            let slash = if entry.is_directory() { "/" } else { "" };
            if self.matches(name.bytes()) {
                result = writeln!(out, "{}{slash}", self.path[..len].escape_ascii());
            }
            if result.is_ok() && entry.is_directory() && depth < DEEPEST_IN_SEARCH {
                result = self.print(out, entry.first_cluster(), len, depth + 1);
            }
            result.is_ok()
        });
        result
    }
}

impl Boot {
    pub fn directory(&self, path: &Path) -> Option<u32> {
        find(path.bytes()).filter(|found| found.is_directory).map(|found| found.first_cluster)
    }
}

fn done(result: Option<()>) -> Result<()> {
    result.ok_or(Error::Failed)
}

impl FileSystem for Boot {
    fn keeps_files(&self) -> bool {
        true
    }

    fn read(&self, path: &Path, offset: u64, out: &mut [u8]) -> Result<usize> {
        read(path.bytes(), offset, out).ok_or(Error::Failed)
    }

    fn status(&self, path: &Path, _: bool) -> Result<Status> {
        let found = find(path.bytes()).ok_or(Error::Failed)?;
        let (kind, permissions) = if found.is_directory { (Kind::Directory, 0o755) } else { (Kind::File, 0o644) };
        Ok(Status { size: found.size.into(), ..Status::new(kind, permissions) })
    }

    /// Programs of this system tell a directory by the slash after its name.
    fn list(&self, path: &Path, show: &mut dyn FnMut(&Entry) -> bool) -> Result<()> {
        let directory = self.directory(path).ok_or(Error::Failed)?;
        volume().ok_or(Error::Failed)?.list_directory(directory, |entry| {
            let name = entry.name();
            let slash: &[u8] = if entry.is_directory() { b"/" } else { b"" };
            let Ok(name) = Path::new(&[name.bytes(), slash]) else { return true };
            show(&Entry { date_and_time: entry.date_and_time(), ..Entry::new(name.bytes(), entry.size().into()) })
        });
        Ok(())
    }

    fn write(&self, path: &Path, data: &[u8]) -> Result<usize> {
        done(write(path.bytes(), data)).map(|()| data.len())
    }

    fn remove(&self, path: &Path) -> Result<()> {
        done(remove(path.bytes()))
    }

    fn make_directory(&self, path: &Path) -> Result<()> {
        let stamp = Stamp::new(clock_chip::date_and_time());
        done(change(|writer, current| writer.make_directory(current, path.bytes(), stamp)))
    }
}

fn has_content(path: &[u8], content: &[u8]) -> bool {
    let mut out = [0; 64];
    read(path, 0, &mut out).is_some_and(|len| out[..len] == *content)
}

fn crash_during(path: &[u8], change: impl FnOnce(&[u8]) -> Option<()>) -> Option<()> {
    if let Some(writer) = WRITER.lock().as_ref() {
        writer.journal().crash_at_next_commit();
    }
    change(path)
}

fn recover() -> bool {
    WRITER.lock().as_ref().and_then(|writer| writer.journal().recover()) == Some(true)
}

fn test_files() -> Option<bool> {
    const NAME: &[u8] = b"JRNLTEST.TXT";
    const CONTENT: &[u8] = b"journaled-atomic-create-ok-M1866";
    remove(NAME);
    write(NAME, CONTENT)?;
    let is_written = has_content(NAME, CONTENT);
    remove(NAME)?;

    crash_during(NAME, |name| write(name, CONTENT))?;
    let is_invisible = find(NAME).is_none();
    let appears = recover() && has_content(NAME, CONTENT) && !recover();
    remove(NAME)?;

    write(NAME, CONTENT)?;
    crash_during(NAME, remove)?;
    let is_still_there = has_content(NAME, CONTENT);
    let disappears = recover() && find(NAME).is_none();
    Some(is_written && is_invisible && appears && is_still_there && disappears)
}

fn test_sectors() -> Option<bool> {
    const START: u64 = 130_944;
    const TARGETS: [u64; 2] = [START + journal::LEN + 2, START + journal::LEN + 3];
    let holds = |value: u8| TARGETS.iter().all(|&target| DRIVE.sector(target) == Some([value; SECTOR]));
    let change = |journal: &Journal<Drive>, value: u8| {
        journal.begin();
        TARGETS.iter().try_for_each(|&target| journal.write(target, &[value; SECTOR]))
    };
    Journal::format(&DRIVE, START)?;
    let (journal, _) = Journal::open(DRIVE, START)?;
    TARGETS.iter().try_for_each(|&target| DRIVE.write(target, &[0xA1; SECTOR]))?;
    change(&journal, 0xB2)?;
    journal.commit()?;
    let is_done = holds(0xB2) && journal.recover() == Some(false);
    journal.crash_at_next_commit();
    change(&journal, 0xD4)?;
    journal.commit()?;
    let is_old = holds(0xB2);
    let is_replayed = journal.recover() == Some(true) && holds(0xD4) && journal.recover() == Some(false);
    Some(is_done && is_old && is_replayed)
}

fn result(works: Option<bool>) -> &'static str {
    if works == Some(true) { "OK" } else { "FAIL" }
}

pub fn test_file_journal() {
    log!("[fatjournal] a crash while a file is made or removed leaves the old or new state: {}", result(test_files()));
}

pub fn test_journal() {
    log!("[journalguest] commit, crash after the commit record and replay on the disk: {}", result(test_sectors()));
}

pub fn print_whole_tree(out: &mut dyn Write) -> fmt::Result {
    start().map_or(Err(fmt::Error), |start| print_tree(out, start, 0))
}

pub fn print_found(out: &mut dyn Write, wanted: &[u8]) -> fmt::Result {
    let mut search = Search { wanted, path: [0; LONGEST_PATH] };
    start().map_or(Err(fmt::Error), |start| search.print(out, start, 0, 0))
}

pub fn free_and_total_bytes() -> (u64, u64) {
    WRITER.lock().as_ref().map_or((0, 0), Writer::free_and_total_bytes)
}

pub fn rename(path: &[u8], name: &[u8]) -> Option<()> {
    change(|writer, current| writer.rename(current, path, name))?;
    trace::file_changed(b'r', Path::new(&[path]).ok()?.as_c());
    Some(())
}
