use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering::*};

use capi::export;

use crate::lock::Lock;
use crate::memory::tables;
use crate::memory::window;
use crate::processes::Process;
use crate::task::{self, Task};
use crate::{log, mappings, user};

const MOST: usize = 256;

/// Two processes can wait for the same word through different addresses, so shared memory goes by its frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Word {
    place: u64,
    process: Option<usize>,
}

#[derive(Clone, Copy)]
struct Waiting {
    word: Word,
    task: *mut Task,
    address: u64,
    expected: i32,
}

struct Table([Option<Waiting>; MOST]);

// SAFETY: the tasks are only used to wake them, which any CPU may do.
unsafe impl Send for Table {}

static WAITING: Lock<Table> = Lock::new(Table([None; MOST]));

fn physical(address: u64) -> Option<u64> {
    tables::translate(tables::root(), address)
}

fn value_at(address: u64) -> Option<i32> {
    // SAFETY: the window maps every frame, and programs change the word at any time.
    Some(unsafe { &*window::<AtomicI32>(physical(address)?) }.load(SeqCst))
}

fn word_at(process: Process, address: u64) -> Option<Word> {
    Some(if mappings::is_shared(process, address) {
        Word { place: physical(address)?, process: None }
    } else {
        Word { place: address, process: Some(process.slot()) }
    })
}

impl Table {
    fn forget(&mut self, task: *mut Task) -> bool {
        let is_its = |place: &&mut Option<Waiting>| place.is_some_and(|waiting| waiting.task == task);
        self.0.iter_mut().filter(is_its).map(|place| *place = None).count() > 0
    }

    fn add(&mut self, waiting: Waiting) -> Option<()> {
        *self.0.iter_mut().find(|place| place.is_none())? = Some(waiting);
        Some(())
    }

    fn wake(&mut self, word: Word, most: usize) -> usize {
        let is_for = |place: &&mut Option<Waiting>| place.is_some_and(|waiting| waiting.word == word);
        let woken = self.0.iter_mut().filter(is_for).take(most).filter_map(Option::take);
        // SAFETY: a task leaves the table before it is freed.
        woken.map(|waiting| unsafe { task::wake(waiting.task) }).count()
    }
}

pub fn forget(task: *mut Task) {
    WAITING.lock().forget(task);
}

/// The word is read through its frame, because a page fault while the table is locked could wait for a program that
/// waits for the table.
fn start_waiting(word: Word, address: u64, expected: i32) -> Option<()> {
    static IS_REPORTED: AtomicU32 = AtomicU32::new(0);
    let mut table = WAITING.lock();
    if value_at(address)? != expected {
        return None;
    }
    let is_added = table.add(Waiting { word, task: task::current(), address, expected });
    drop(table);
    if is_added.is_none() && IS_REPORTED.swap(1, Relaxed) == 0 {
        log!("[futex] all {MOST} places are taken, so a program goes on without waiting");
    }
    is_added
}

/// Any wake-up ends it, or a signal could not reach the thread.
fn wait(process: Process, address: u64, expected: i32, most_ms: Option<u64>) -> Option<()> {
    start_waiting(word_at(process, address)?, address, expected)?;
    match most_ms {
        Some(most_ms) => task::sleep_until_woken(most_ms),
        None => task::block(),
    }
    let is_still_waiting = WAITING.lock().forget(task::current());
    (most_ms.is_none() || !is_still_waiting).then_some(())
}

pub fn wake(process: Process, address: u64, most: usize) -> Option<usize> {
    let word = word_at(process, address)?;
    Some(WAITING.lock().wake(word, most))
}

/// A thread that ends clears its word and wakes who waits for that, even if its memory is already gone.
pub fn clear_and_wake(process: Process, address: u64) {
    if user::write(address, &0i32.to_ne_bytes()) {
        wake(process, address, 1);
    } else {
        WAITING.lock().wake(Word { place: address, process: Some(process.slot()) }, 1);
    }
}

export! {
    unsafe fn app_futex_forget(task: *mut core::ffi::c_void) { forget(task.cast()) }
}

export! {
    fn app_futex(address: u64, operation: c_int, value: c_int, most_ms: c_long) -> c_long {
        const WAIT: c_int = 0;
        const WAKE: c_int = 1;
        let process = Process::current().filter(|_| address.is_multiple_of(4) && user::is_range_ready(address, 4));
        let Some(process) = process else { return -1 };
        match operation {
            WAIT => wait(process, address, value, u64::try_from(most_ms).ok()).map_or(-1, |()| 0),
            WAKE => wake(process, address, value.max(0) as usize).map_or(-1, |count| count as c_long),
            _ => -1,
        }
    }
    fn app_futex_dump() {
        for waiting in WAITING.lock().0.iter().flatten() {
            // SAFETY: a task leaves the table before it is freed.
            let task = unsafe { &*waiting.task };
            let page = tables::translate(task.cr3, waiting.address);
            // SAFETY: as in `value_at`.
            let now = page.map(|page| unsafe { &*window::<AtomicI32>(page) }.load(Relaxed));
            log!(
                "[futex] tid {} waits at {:#x} because it was {}. It is {now:?} now",
                task.id,
                waiting.address,
                waiting.expected
            );
        }
    }
}
