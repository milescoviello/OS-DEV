use alloc::vec::Vec;
use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering::*};

use crate::lock::Lock;
use crate::mappings::Memory;
use crate::memory::tables;
use crate::memory::window;
use crate::processes::Process;
use crate::task::{self, Task};
use crate::timer::Deadline;
use crate::wait::is_interrupted;
use crate::{log, mappings, user};

/// Two processes can wait for the same word through different addresses, so shared memory goes by its frame. The table
/// of who waits must not be locked while a word is looked up, because that can sleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Word {
    place: u64,
    memory: Option<usize>,
}

#[derive(Clone, Copy)]
pub struct Wanted {
    word: Word,
    address: u64,
    expected: i32,
    bits: u32,
}

#[derive(Clone, Copy)]
struct Waiting {
    task: *mut Task,
    index: usize,
    wanted: Wanted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Woken(usize),
    WasDifferent,
    TimeIsOver,
    Interrupted,
}

struct Table(Vec<Option<Waiting>>);

// SAFETY: the tasks are only used to wake them, which any CPU may do.
unsafe impl Send for Table {}

pub const EVERY_BIT: u32 = u32::MAX;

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
        Word { place: physical(address)?, memory: None }
    } else {
        Word { place: address, memory: process.memory().map(Memory::number) }
    })
}

impl Wanted {
    pub fn new(process: Process, address: u64, expected: i32, bits: u32) -> Option<Self> {
        Some(Self { word: word_at(process, address)?, address, expected, bits })
    }
}

impl Table {
    fn of(&mut self, task: *mut Task) -> impl Iterator<Item = &mut Option<Waiting>> {
        self.0.iter_mut().filter(move |place| place.is_some_and(|waiting| waiting.task == task))
    }

    fn woken(&mut self, task: *mut Task, count: usize) -> Option<usize> {
        let left = self.of(task).flatten().fold(0_u128, |left, waiting| left | 1 << waiting.index);
        Some(left.trailing_ones() as usize).filter(|&first| first < count)
    }

    fn forget(&mut self, task: *mut Task) {
        self.of(task).for_each(|place| *place = None);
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

    fn at(&mut self, word: Word, bits: u32) -> impl Iterator<Item = &mut Option<Waiting>> {
        let is_for = move |waiting: Waiting| waiting.wanted.word == word && waiting.wanted.bits & bits != 0;
        self.0.iter_mut().filter(move |place| place.is_some_and(is_for))
    }

    fn wake(&mut self, word: Word, most: usize, bits: u32) -> usize {
        let woken = self.at(word, bits).take(most).filter_map(Option::take);
        // SAFETY: a task leaves the table before it is freed.
        woken.map(|waiting| unsafe { task::wake(waiting.task) }).count()
    }

    fn start_waiting(&mut self, all: &[Wanted]) -> Result<(), Ended> {
        static IS_REPORTED: AtomicU32 = AtomicU32::new(0);
        for (index, &wanted) in all.iter().enumerate() {
            if value_at(wanted.address) != Some(wanted.expected) {
                return Err(Ended::WasDifferent);
            }
            let is_added = self.add(Waiting { task: task::current(), index, wanted }).is_some();
            if !is_added && IS_REPORTED.swap(1, Relaxed) == 0 {
                log!("[futex] no memory for another waiter, so a program goes on without waiting");
            }
            is_added.then_some(()).ok_or(Ended::WasDifferent)?;
        }
        Ok(())
    }
}

pub fn forget(task: *mut Task) {
    WAITING.lock().forget(task);
}

/// The words are read through their frames, because a page fault while the table is locked could wait for a program
/// that waits for the table. A wake-up that was meant for an earlier wait can arrive during this one.
pub fn wait(all: &[Wanted], most_ms: Option<u64>) -> Ended {
    let (task, end) = (task::current(), most_ms.map(Deadline::after_ms));
    let mut table = WAITING.lock();
    if let Err(ended) = table.start_waiting(all) {
        table.forget(task);
        return ended;
    }
    drop(table);
    let reason = loop {
        if let Some(index) = WAITING.lock().woken(task, all.len()) {
            break Ended::Woken(index);
        }
        if is_interrupted() {
            break Ended::Interrupted;
        }
        match end.map(Deadline::left_ms) {
            Some(0) => break Ended::TimeIsOver,
            Some(left_ms) => task::sleep_until_woken(left_ms),
            None => task::block(),
        }
    };
    let mut table = WAITING.lock();
    let woken = table.woken(task, all.len());
    table.forget(task);
    woken.map_or(reason, Ended::Woken)
}

pub fn wake_some(process: Process, address: u64, most: usize, bits: u32) -> Option<usize> {
    let word = word_at(process, address)?;
    Some(WAITING.lock().wake(word, most, bits))
}

pub fn wake(process: Process, address: u64, most: usize) -> Option<usize> {
    wake_some(process, address, most, EVERY_BIT)
}

pub enum Moved {
    Waiters(usize),
    WasDifferent,
    NoSuchWord,
}

pub fn wake_or_move(
    process: Process,
    [from, to]: [u64; 2],
    [woken, moved]: [usize; 2],
    expected: Option<i32>,
) -> Moved {
    let (Some(old), Some(new)) = (word_at(process, from), word_at(process, to)) else { return Moved::NoSuchWord };
    let mut table = WAITING.lock();
    if expected.is_some() && value_at(from) != expected {
        return Moved::WasDifferent;
    }
    let woken = table.wake(old, woken, EVERY_BIT);
    let moved = table.at(old, EVERY_BIT).take(moved).flatten().map(|waiting| {
        waiting.wanted.word = new;
        waiting.wanted.address = to;
    });
    Moved::Waiters(woken + moved.count())
}

/// A thread that ends clears its word and wakes who waits for that, even if its memory is already gone.
pub fn clear_and_wake(process: Process, address: u64) {
    if user::write(address, &0i32.to_ne_bytes()) {
        wake(process, address, 1);
    } else {
        WAITING.lock().wake(Word { place: address, memory: process.memory().map(Memory::number) }, 1, EVERY_BIT);
    }
}

pub fn futex(address: u64, operation: c_int, value: c_int, most_ms: c_long) -> c_long {
    const WAIT: c_int = 0;
    const WAKE: c_int = 1;
    let process = Process::current().filter(|_| address.is_multiple_of(4) && user::is_range_ready(address, 4));
    let Some(process) = process else { return -1 };
    match operation {
        WAIT => {
            let wanted = Wanted::new(process, address, value, EVERY_BIT);
            let ended = wanted.map(|wanted| wait(&[wanted], u64::try_from(most_ms).ok()));
            if matches!(ended, Some(Ended::Woken(_))) { 0 } else { -1 }
        }
        WAKE => wake(process, address, value.max(0) as usize).map_or(-1, |count| count as c_long),
        _ => -1,
    }
}

pub fn log_waiting() {
    for waiting in WAITING.lock().0.iter().flatten() {
        // SAFETY: a task leaves the table before it is freed.
        let task = unsafe { &*waiting.task };
        let page = tables::translate(task.cr3, waiting.wanted.address);
        // SAFETY: as in `value_at`.
        let now = page.map(|page| unsafe { &*window::<AtomicI32>(page) }.load(Relaxed));
        log!(
            "[futex] tid {} waits at {:#x} because it was {}. It is {now:?} now",
            task.id,
            waiting.wanted.address,
            waiting.wanted.expected
        );
    }
}
