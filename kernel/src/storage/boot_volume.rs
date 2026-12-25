use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use capi::export;
use capi::memory::{slice, text};
use disk::fat::{Entry, Found, Stamp, Volume, Writer};
use disk::journal::{self, Journal};
use disk::{Disk, SECTOR};

use super::ata::Drive;
use crate::bindings::{vfs_dirent, vfs_ops, vfs_register};
use crate::lock::TaskLock;
use crate::log;
use crate::once::Once;
use crate::text::print_to;
use crate::timer::clock_chip;

const DRIVE: Drive = Drive::ALL[0];
const DEEPEST_IN_TREE: usize = 5;
const DEEPEST_IN_SEARCH: usize = 6;
const LONGEST_PATH: usize = 200;

/// Reading takes no lock: a program's memory can be part of a file here, so a page fault while the writer copies from it
/// reads the volume in the middle of a change.
static READER: Once<Option<Volume<Drive>>> = Once::new();
static WRITER: TaskLock<Option<Writer<Drive>>> = TaskLock::new(None);
static CURRENT: AtomicU32 = AtomicU32::new(0);

fn mount() -> Option<()> {
    let volume = READER.get(|| Volume::open(DRIVE, 0)).as_ref()?;
    CURRENT.store(volume.root(), Relaxed);
    let (journal, _) = Journal::open(DRIVE, volume.end())?;
    *WRITER.lock() = Some(Writer::new(Volume::open(journal, 0)?));
    Some(())
}

fn volume() -> Option<&'static Volume<Drive>> {
    READER.done()?.as_ref()
}

fn find(path: &[u8]) -> Option<Found> {
    volume()?.find_from(CURRENT.load(Relaxed), path)
}

fn directory(path: &[u8]) -> Option<u32> {
    find(path).filter(|found| found.is_directory).map(|found| found.first_cluster)
}

fn read(path: &[u8], offset: u64, out: &mut [u8]) -> Option<usize> {
    let file = find(path).filter(|found| !found.is_directory)?;
    volume()?.read_file(&file, offset, out)
}

fn change<T>(change: impl FnOnce(&mut Writer<Drive>, u32) -> Option<T>) -> Option<T> {
    change(WRITER.lock().as_mut()?, CURRENT.load(Relaxed))
}

fn write(path: &[u8], data: &[u8]) -> Option<()> {
    let stamp = Stamp::new(clock_chip::date_and_time());
    change(|writer, current| writer.write(current, path, data, stamp))
}

fn remove(path: &[u8]) -> Option<()> {
    change(|writer, current| writer.remove(current, path))
}

fn show(entry: &Entry, out: &mut vfs_dirent) {
    let name = entry.name();
    out.name.fill(0);
    let slash = entry.is_directory().then_some(&b'/');
    let shown = name.bytes().iter().chain(slash);
    out.name.iter_mut().zip(shown).for_each(|(to, byte)| *to = byte.cast_signed());
    out.size = entry.size();
    (out.date, out.time) = entry.date_and_time();
}

fn list(directory: u32, out: &mut [vfs_dirent]) -> usize {
    let Some(volume) = volume() else { return 0 };
    let mut places = out.iter_mut();
    let mut count = 0;
    volume.list_directory(directory, |entry| {
        let Some(place) = places.next() else { return false };
        show(entry, place);
        count += 1;
        true
    });
    count
}

fn print_tree(out: &mut impl Write, directory: u32, depth: usize) -> fmt::Result {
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

    fn print(&mut self, out: &mut impl Write, directory: u32, before: usize, depth: usize) -> fmt::Result {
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

fn status(result: Option<()>) -> c_long {
    if result.is_some() { 0 } else { -1 }
}

mod operations {
    use super::*;

    // SAFETY, for all of these: the C calls them with C strings and with buffers of the size that it passes.

    pub unsafe extern "C" fn list(out: *mut vfs_dirent, most: c_int) -> c_int {
        // SAFETY: see above.
        let out = unsafe { core::slice::from_raw_parts_mut(out, most.max(0) as usize) };
        super::list(CURRENT.load(Relaxed), out) as c_int
    }

    pub unsafe extern "C" fn list_path(path: *const c_char, out: *mut vfs_dirent, most: c_int) -> c_int {
        // SAFETY: see above.
        let (path, out) = unsafe { (text(path), core::slice::from_raw_parts_mut(out, most.max(0) as usize)) };
        directory(path).map_or(-1, |directory| super::list(directory, out) as c_int)
    }

    pub unsafe extern "C" fn read(path: *const c_char, out: *mut c_void, room: c_ulong) -> c_long {
        // SAFETY: see above.
        unsafe { read_at(path, out, room, 0) }
    }

    pub unsafe extern "C" fn read_at(path: *const c_char, out: *mut c_void, room: c_ulong, offset: u64) -> c_long {
        // SAFETY: see above.
        let (path, out) = unsafe { (text(path), core::slice::from_raw_parts_mut(out.cast(), room as usize)) };
        super::read(path, offset, out).map_or(-1, |len| len as c_long)
    }

    pub unsafe extern "C" fn write(path: *const c_char, data: *const c_void, len: c_ulong) -> c_long {
        // SAFETY: see above.
        let (path, data) = unsafe { (text(path), slice(data.cast(), len as usize)) };
        super::write(path, data).map_or(-1, |()| len as c_long)
    }

    pub unsafe extern "C" fn remove(path: *const c_char) -> c_long {
        // SAFETY: see above.
        status(super::remove(unsafe { text(path) }))
    }

    pub unsafe extern "C" fn make_directory(path: *const c_char) -> c_long {
        // SAFETY: see above.
        let path = unsafe { text(path) };
        let stamp = Stamp::new(clock_chip::date_and_time());
        status(change(|writer, current| writer.make_directory(current, path, stamp)))
    }

    pub unsafe extern "C" fn rename(path: *const c_char, name: *const c_char) -> c_long {
        // SAFETY: see above.
        let (path, name) = unsafe { (text(path), text(name)) };
        status(change(|writer, current| writer.rename(current, path, name)))
    }

    pub unsafe extern "C" fn change_directory(path: *const c_char) -> c_int {
        // SAFETY: see above.
        let directory = directory(unsafe { text(path) });
        directory.map_or(-1, |directory| {
            CURRENT.store(directory, Relaxed);
            0
        })
    }

    pub unsafe extern "C" fn stat(path: *const c_char, size: *mut u32, is_directory: *mut c_int) -> c_long {
        // SAFETY: see above.
        let (path, size, is_directory) = unsafe { (text(path), size.as_mut(), is_directory.as_mut()) };
        let Some(found) = super::find(path) else { return -1 };
        if let Some(size) = size {
            *size = found.size;
        }
        if let Some(is_directory) = is_directory {
            *is_directory = found.is_directory.into();
        }
        0
    }

    pub unsafe extern "C" fn tree(out: *mut c_char, size: c_int) -> c_long {
        // SAFETY: see above.
        unsafe { print_to(out, size, |out| print_tree(out, CURRENT.load(Relaxed), 0)) }.into()
    }

    pub unsafe extern "C" fn search(wanted: *const c_char, out: *mut c_char, size: c_int) -> c_long {
        // SAFETY: see above.
        unsafe {
            let mut search = Search { wanted: text(wanted), path: [0; LONGEST_PATH] };
            print_to(out, size, |out| search.print(out, CURRENT.load(Relaxed), 0, 0)).into()
        }
    }

    pub unsafe extern "C" fn space(free: *mut u64, total: *mut u64) {
        let bytes = WRITER.lock().as_ref().map_or((0, 0), Writer::free_and_total_bytes);
        // SAFETY: see above.
        unsafe {
            free.write(bytes.0);
            total.write(bytes.1);
        }
    }
}

static OPERATIONS: vfs_ops = vfs_ops {
    list: Some(operations::list),
    read: Some(operations::read),
    write: Some(operations::write),
    remove: Some(operations::remove),
    mkdir: Some(operations::make_directory),
    chdir: Some(operations::change_directory),
    tree: Some(operations::tree),
    df: Some(operations::space),
    find: Some(operations::search),
    rename: Some(operations::rename),
    pread: Some(operations::read_at),
    stat_path: Some(operations::stat),
    list_path: Some(operations::list_path),
    pwrite: None,
};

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

export! {
    fn fat32_mount() -> c_int {
        if mount().is_none() {
            return -1;
        }
        // SAFETY: the table and what it points to are constants.
        unsafe { vfs_register((&raw const OPERATIONS).cast_mut()) };
        0
    }
    fn fat32_get_cwd() -> u32 { CURRENT.load(Relaxed) }
    fn fat32_set_cwd(directory: u32) {
        let root = volume().map_or(0, Volume::root);
        CURRENT.store(if directory == 0 { root } else { directory }, Relaxed);
    }
    fn fat32_journal_selftest() {
        log!("[fatjournal] a crash while a file is made or removed leaves the old or new state: {}", result(test_files()));
    }
    fn journal_selftest() {
        log!("[journalguest] commit, crash after the commit record and replay on the disk: {}", result(test_sectors()));
    }
}
