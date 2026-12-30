pub mod self_test;

use core::ffi::c_void;
use core::ops::Range;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::lock::{Lock, TaskLock, with_interrupts};
use crate::memory::frames::{self, Frame};
use crate::memory::tables::{self, NO_EXECUTE, WRITABLE};
use crate::memory::{PAGE, flush};
use crate::{log, task};

const MOST: usize = 2048;
const LARGEST: u64 = 4 << 30;
const PAGES_AT_ONCE: usize = 128;
/// Each file has room here for its largest size, so it never moves while someone uses it.
const PLACES: Range<u64> = 0xFFFF_A000_0000_0000..0xFFFF_A000_0000_0000 + MOST as u64 * LARGEST;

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

struct Entry {
    state: State,
    users: u32,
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
/// Growing takes memory page by page, which can take long. A lock for each file would take 224 KiB.
static GROWING: [TaskLock<()>; 64] = [const { TaskLock::new(()) }; 64];

impl Entry {
    const FREE: Self = Self { state: State::Free, users: 0, seals: 0, size: 0, pages: 0 };
}

fn claim(entries: &mut [Entry; MOST]) -> Option<File> {
    let index = entries.iter().position(|entry| entry.state == State::Free)?;
    entries[index] = Entry { state: State::Used, users: 1, ..Entry::FREE };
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
        let mut file = claim(&mut ENTRIES.lock());
        if file.is_none() {
            with_interrupts(end_all);
            file = claim(&mut ENTRIES.lock());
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

    fn address(self) -> u64 {
        PLACES.start + self.0 as u64 * LARGEST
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
        const LEFT_FOR_OTHERS: u64 = 32 << 20;
        let more = wanted.saturating_sub(self.info().room);
        if wanted > LARGEST || more > 0 && more + LEFT_FOR_OTHERS > frames::bytes_free() {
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
            let _turn = GROWING[self.0 % GROWING.len()].lock();
            self.grow_room(wanted)
        })
    }

    pub fn resize(self, size: u64) -> Option<()> {
        with_interrupts(|| {
            let _turn = GROWING[self.0 % GROWING.len()].lock();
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
            // New pages are empty already. What an older and larger size left behind is not.
            let used = size.min(self.info().room);
            self.grow_room(size)?;
            if used > before {
                // SAFETY: the file has room for its new size, and its pages stay as long as it has users.
                unsafe { self.at(before).write_bytes(0, (used - before) as usize) };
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

unsafe extern "C" fn end_files(_: *mut c_void) {
    const LOOK_AGAIN_MS: u64 = 200;
    loop {
        end_all();
        task::sleep_ms(LOOK_AGAIN_MS);
    }
}

pub fn start() {
    // Every program gets a copy of the topmost table, so what is added to it later is missing for those that run.
    if tables::share_from_now_on(tables::root(), &PLACES).is_none() {
        log!("[memfd] no memory for the tables of shared memory");
    }
    // SAFETY: the task takes no argument.
    unsafe { task::new::create(end_files, null_mut(), task::new::Plan::KERNEL) };
}
