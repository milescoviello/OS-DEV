use alloc::vec::Vec;
use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering::*};

use crate::lock::Lock;
use crate::memory::tables;
use crate::memory::window;
use crate::processes::Process;
use crate::task::{self, Task};
use crate::timer::{self, NS_PER_MS};
use crate::wait::is_interrupted;
use crate::{log, mappings, user};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Woken,
    WasDifferent,
    TimeIsOver,
    Interrupted,
}

struct Table(Vec<Option<Waiting>>);

// SAFETY: the tasks are only used to wake them, which any CPU may do.
unsafe impl Send for Table {}

static WAITING: Lock<Table> = Lock::new(Table(Vec::new()));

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
    fn has(&self, task: *mut Task) -> bool {
        self.0.iter().flatten().any(|waiting| waiting.task == task)
    }

    fn forget(&mut self, task: *mut Task) -> bool {
        let is_its = |place: &&mut Option<Waiting>| place.is_some_and(|waiting| waiting.task == task);
        self.0.iter_mut().filter(is_its).map(|place| *place = None).count() > 0
    }

    fn add(&mut self, waiting: Waiting) -> Option<()> {
        if let Some(place) = self.0.iter_mut().find(|place| place.is_none()) {
            *place = Some(waiting);
        } else {
            self.0.try_reserve(1).ok()?;
            self.0.push(Some(waiting));
        }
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
        log!("[futex] no memory for another waiter, so a program goes on without waiting");
    }
    is_added
}

/// A wake-up that was meant for an earlier wait can arrive during this one.
pub fn wait(process: Process, address: u64, expected: i32, most_ms: Option<u64>) -> Ended {
    let end = most_ms.map(|ms| timer::ns().saturating_add(ms.saturating_mul(NS_PER_MS)));
    if word_at(process, address).and_then(|word| start_waiting(word, address, expected)).is_none() {
        return Ended::WasDifferent;
    }
    let reason = loop {
        if !WAITING.lock().has(task::current()) {
            return Ended::Woken;
        }
        if is_interrupted() {
            break Ended::Interrupted;
        }
        match end.map(|end| end.saturating_sub(timer::ns())) {
            Some(0) => break Ended::TimeIsOver,
            Some(left) => task::sleep_until_woken(left.div_ceil(NS_PER_MS)),
            None => task::block(),
        }
    };
    if WAITING.lock().forget(task::current()) { reason } else { Ended::Woken }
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

pub fn futex(address: u64, operation: c_int, value: c_int, most_ms: c_long) -> c_long {
    const WAIT: c_int = 0;
    const WAKE: c_int = 1;
    let process = Process::current().filter(|_| address.is_multiple_of(4) && user::is_range_ready(address, 4));
    let Some(process) = process else { return -1 };
    match operation {
        WAIT if wait(process, address, value, u64::try_from(most_ms).ok()) == Ended::Woken => 0,
        WAKE => wake(process, address, value.max(0) as usize).map_or(-1, |count| count as c_long),
        _ => -1,
    }
}

pub fn log_waiting() {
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
