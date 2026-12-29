mod programs;
pub mod self_test;

use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub use programs::{add_name, open, remove, start};

use crate::lock::{Lock, TaskLock, with_interrupts};
use crate::log;
use crate::memory::frames::{self, Frame};
use crate::memory::tables::{self, NO_EXECUTE, WRITABLE};
use crate::memory::{PAGE, flush};

const MOST: usize = 2048;
const LARGEST: u64 = 16 << 20;
const LONGEST_NAME: usize = 63;
const PAGES_AT_ONCE: usize = 128;
/// Each file has room here for its largest size, so it never moves while someone uses it.
const PLACES: u64 = 0xFFFF_9030_0000_0000;

pub const NO_MORE_SEALS: u32 = 1 << 0;
pub const NEVER_SHRINKS: u32 = 1 << 1;
pub const NEVER_GROWS: u32 = 1 << 2;
pub const NEVER_CHANGES: u32 = 1 << 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    Used,
    /// Its pages are still mapped, and another CPU may still remember where.
    Ending,
}

#[derive(Clone, Copy)]
struct Name {
    bytes: [u8; LONGEST_NAME],
    len: usize,
}

struct Entry {
    state: State,
    users: u32,
    name: Name,
    second_name: Option<Name>,
    is_listed: bool,
    seals: u32,
    size: u64,
    pages: u64,
}

pub struct Info {
    pub start: *mut u8,
    pub size: u64,
    pub room: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File(usize);

/// Counts as one user of the file.
#[derive(Debug, PartialEq, Eq)]
pub struct Shared(File);

impl Shared {
    pub fn new(file: File) -> Self {
        file.share();
        Self(file)
    }

    pub fn from_owned(file: File) -> Self {
        Self(file)
    }

    pub fn file(&self) -> File {
        self.0
    }
}

impl Clone for Shared {
    fn clone(&self) -> Self {
        Self::new(self.0)
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.0.release();
    }
}

static ENTRIES: Lock<[Entry; MOST]> = Lock::new([const { Entry::FREE }; MOST]);
/// Growing takes memory page by page, which can take long.
static GROWING: [TaskLock<()>; MOST] = [const { TaskLock::new(()) }; MOST];

impl Name {
    const NONE: Self = Self { bytes: [0; LONGEST_NAME], len: 0 };

    fn new(name: &[u8]) -> Self {
        let mut new = Self::NONE;
        new.len = name.len().min(LONGEST_NAME);
        new.bytes[..new.len].copy_from_slice(&name[..new.len]);
        new
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl Entry {
    const FREE: Self = Self {
        state: State::Free,
        users: 0,
        name: Name::NONE,
        second_name: None,
        is_listed: false,
        seals: 0,
        size: 0,
        pages: 0,
    };

    fn is_named(&self, name: &[u8]) -> bool {
        let mut names = [Some(&self.name), self.second_name.as_ref()].into_iter().flatten();
        self.state == State::Used && self.is_listed && names.any(|own| own.as_bytes() == name)
    }
}

fn claim(entries: &mut [Entry; MOST], name: &[u8]) -> Option<File> {
    let index = entries.iter().position(|entry| entry.state == State::Free)?;
    entries[index] = Entry { state: State::Used, users: 1, name: Name::new(name), ..Entry::FREE };
    Some(File(index))
}

fn report_most(name: &[u8]) {
    static HIGHEST: AtomicU64 = AtomicU64::new(0);
    let used = ENTRIES.lock().iter().filter(|entry| entry.state == State::Used).count() as u64;
    if HIGHEST.fetch_max(used, Relaxed) < used {
        log!("[memfd] {used} of {MOST} shared-memory objects live (new peak) -- '{}'", name.escape_ascii());
    }
}

fn report_full(name: &[u8]) {
    static REPORTS: AtomicU64 = AtomicU64::new(0);
    if REPORTS.fetch_add(1, Relaxed) == 0 {
        log!(
            "[memfd] TABLE FULL: all {MOST} shared-memory objects are in use, refusing to create '{}'. Something is \
             not giving references back.",
            name.escape_ascii()
        );
    }
}

fn free_pages(batch: &[u64]) {
    if flush::others_forget() {
        batch.iter().for_each(|&page| frames::release(page));
    } else {
        log!("[memfd] {} pages of an ended file are kept: another CPU may still use them", batch.len());
    }
}

fn end(index: usize) {
    let pages = {
        let mut entries = ENTRIES.lock();
        if entries[index].state != State::Ending || entries[index].pages == 0 {
            return;
        }
        core::mem::take(&mut entries[index].pages)
    };
    let mut batch = [0; PAGES_AT_ONCE];
    let mut len = 0;
    for page in 0..pages {
        let address = File(index).address() + page * PAGE;
        if let Some(frame) = tables::translate(tables::root(), address) {
            tables::unmap(address);
            batch[len] = frame & !(PAGE - 1);
            len += 1;
        }
        if len == batch.len() || page + 1 == pages {
            free_pages(&batch[..len]);
            len = 0;
        }
    }
    ENTRIES.lock()[index] = Entry::FREE;
}

impl File {
    pub fn new(name: &[u8]) -> Option<Self> {
        let mut file = claim(&mut ENTRIES.lock(), name);
        if file.is_none() {
            with_interrupts(end_all);
            file = claim(&mut ENTRIES.lock(), name);
        }
        if file.is_some() {
            report_most(name)
        } else {
            report_full(name)
        }
        file
    }

    pub fn get(index: i32) -> Option<Self> {
        let index = usize::try_from(index).ok()?;
        (ENTRIES.lock().get(index)?.state == State::Used).then_some(Self(index))
    }

    pub fn index(self) -> i32 {
        self.0 as i32
    }

    pub fn find(name: &[u8]) -> Option<Self> {
        let mut entries = ENTRIES.lock();
        let index = entries.iter().position(|entry| entry.is_named(name))?;
        entries[index].users += 1;
        Some(Self(index))
    }

    /// The list itself is one more user, so a listed file stays when every program closed it.
    pub fn new_listed(name: &[u8]) -> Option<Self> {
        let file = Self::new(name)?;
        let mut entries = ENTRIES.lock();
        entries[file.0].is_listed = true;
        entries[file.0].users += 1;
        Some(file)
    }

    pub fn add_name(name: &[u8], new: &[u8]) -> bool {
        let mut entries = ENTRIES.lock();
        let found = entries.iter_mut().find(|entry| entry.is_named(name) && entry.second_name.is_none());
        found.map(|entry| entry.second_name = Some(Name::new(new))).is_some()
    }

    pub fn take_off_list(name: &[u8]) -> Option<()> {
        let file = {
            let mut entries = ENTRIES.lock();
            let index = entries.iter().position(|entry| entry.is_named(name))?;
            let entry = &mut entries[index];
            if let Some(second) = entry.second_name.take() {
                if entry.name.as_bytes() == name {
                    entry.name = second;
                }
                return Some(());
            }
            entry.is_listed = false;
            Self(index)
        };
        file.release();
        Some(())
    }

    fn address(self) -> u64 {
        PLACES + self.0 as u64 * LARGEST
    }

    fn at(self, offset: u64) -> *mut u8 {
        core::ptr::with_exposed_provenance_mut((self.address() + offset) as usize)
    }

    pub fn share(self) {
        ENTRIES.lock()[self.0].users += 1;
    }

    /// The pages are given back later, because asking the other CPUs to forget them needs interrupts.
    pub fn release(self) {
        let mut entries = ENTRIES.lock();
        let entry = &mut entries[self.0];
        entry.users = entry.users.saturating_sub(1);
        if entry.users == 0 && entry.state == State::Used {
            *entry = Entry { pages: entry.pages, ..Entry::FREE };
            if entry.pages > 0 {
                entry.state = State::Ending;
            }
        }
    }

    pub fn users(self) -> u32 {
        ENTRIES.lock()[self.0].users
    }

    pub fn info(self) -> Info {
        let entries = ENTRIES.lock();
        let Entry { size, pages, .. } = entries[self.0];
        Info { start: self.at(0), size, room: pages * PAGE }
    }

    pub fn seal(self, more: u32) -> Option<u32> {
        let mut entries = ENTRIES.lock();
        let seals = &mut entries[self.0].seals;
        if more != 0 && *seals & NO_MORE_SEALS != 0 {
            return None;
        }
        *seals |= more;
        Some(*seals)
    }

    fn grow_room(self, wanted: u64) -> Option<()> {
        if wanted > LARGEST {
            return None;
        }
        loop {
            let pages = ENTRIES.lock()[self.0].pages;
            if pages * PAGE >= wanted {
                return Some(());
            }
            let frame = Frame::zeroed()?;
            tables::map(tables::root(), self.address() + pages * PAGE, frame.address(), WRITABLE | NO_EXECUTE)?;
            frame.into_address();
            ENTRIES.lock()[self.0].pages += 1;
        }
    }

    pub fn reserve(self, wanted: u64) -> Option<()> {
        with_interrupts(|| {
            let _turn = GROWING[self.0].lock();
            self.grow_room(wanted)
        })
    }

    pub fn resize(self, size: u64) -> Option<()> {
        with_interrupts(|| {
            let _turn = GROWING[self.0].lock();
            let (before, seals) = {
                let entries = ENTRIES.lock();
                (entries[self.0].size, entries[self.0].seals)
            };
            let forbids = NEVER_CHANGES | if size < before { NEVER_SHRINKS } else { NEVER_GROWS };
            if size == before {
                return Some(());
            }
            if seals & forbids != 0 {
                return None;
            }
            self.grow_room(size)?;
            if size > before {
                // SAFETY: the file has room for its new size, and its pages stay as long as it has users.
                unsafe { self.at(before).write_bytes(0, (size - before) as usize) };
            }
            ENTRIES.lock()[self.0].size = size;
            Some(())
        })
    }

    pub fn read(self, offset: u64, out: &mut [u8]) -> usize {
        let len = self.info().size.saturating_sub(offset).min(out.len() as u64) as usize;
        // SAFETY: the file has these bytes, and other users change them only byte by byte.
        unsafe { self.at(offset).copy_to_nonoverlapping(out.as_mut_ptr(), len) };
        len
    }

    pub fn write(self, offset: u64, data: &[u8]) -> Option<()> {
        let seals = self.seal(0)?;
        let end = offset.checked_add(data.len() as u64)?;
        if seals & NEVER_CHANGES != 0 {
            return None;
        }
        if end > self.info().size {
            self.resize(end)?;
        }
        // SAFETY: as in `read`.
        unsafe { self.at(offset).copy_from_nonoverlapping(data.as_ptr(), data.len()) };
        Some(())
    }

    pub fn frame_at(self, offset: u64) -> Option<u64> {
        (offset < self.info().room).then(|| tables::translate(tables::root(), self.address() + offset)).flatten()
    }
}

fn end_all() {
    (0..MOST).for_each(end);
}
