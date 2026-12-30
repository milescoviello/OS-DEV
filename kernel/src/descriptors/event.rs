use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::kinds::{Caller, FAILED, File, Refusal, Step};
use super::polling::Again;
use crate::lock::Lock;
use crate::processes::Process;
use crate::task::Task;
use crate::timer::{self, Deadline};
use crate::wait::{Wait, Waiters};

const WORD: usize = size_of::<u64>();
const LARGEST: u64 = u64::MAX - 1;

struct Counter {
    value: u64,
    waiting: Waiters,
}

static COUNTERS: Lock<Vec<Option<Counter>>> = Lock::new(Vec::new());
/// Another thread can set a timer to an earlier time while one waits for it.
static WAIT_FOR_TIMERS: Lock<Waiters> = Lock::new(Waiters::new());

pub struct Event {
    index: usize,
    gives_one: bool,
}

#[derive(Clone, Copy, Default)]
struct Due {
    at_ns: Option<u64>,
    interval_ns: u64,
    follows_the_clock: bool,
}

pub struct Timer(Lock<Due>);

pub fn forget(task: *mut Task) {
    COUNTERS.lock().iter_mut().flatten().for_each(|counter| counter.waiting.forget(task));
    WAIT_FOR_TIMERS.lock().forget(task);
}

fn write_word(out: &mut [u8], word: u64) -> Step {
    out[..WORD].copy_from_slice(&word.to_ne_bytes());
    Step::Done(Ok(WORD))
}

impl Event {
    pub fn new(value: u32, gives_one: bool) -> Option<Self> {
        let mut counters = COUNTERS.lock();
        let index = counters.iter().position(Option::is_none).unwrap_or(counters.len());
        if index == counters.len() {
            counters.try_reserve(1).ok()?;
            counters.push(None);
        }
        counters[index] = Some(Counter { value: value.into(), waiting: Waiters::new() });
        Some(Self { index, gives_one })
    }

    fn with<T>(&self, or: T, work: impl FnOnce(&mut Counter) -> T) -> T {
        COUNTERS.lock()[self.index].as_mut().map_or(or, work)
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        let mut counters = COUNTERS.lock();
        if let Some(mut counter) = counters[self.index].take() {
            counter.waiting.wake();
        }
    }
}

impl File for Event {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        if out.len() < WORD {
            return Step::Done(Err(Refusal::NotPossible));
        }
        self.with(FAILED, |counter| {
            counter.waiting.leave();
            if counter.value == 0 {
                counter.waiting.join_if(by.wait);
                return Step::Blocked { moved: 0 };
            }
            let taken = if self.gives_one { 1 } else { counter.value };
            if counter.value == LARGEST {
                counter.waiting.wake();
            }
            counter.value -= taken;
            write_word(out, taken)
        })
    }

    fn write(&self, by: Caller, data: &[u8]) -> Step {
        let more = data.first_chunk().map(|word| u64::from_ne_bytes(*word));
        let Some(more) = more.filter(|&more| more <= LARGEST) else {
            return Step::Done(Err(Refusal::NotPossible));
        };
        self.with(FAILED, |counter| {
            counter.waiting.leave();
            if more > LARGEST - counter.value {
                counter.waiting.join_if(by.wait);
                return Step::Blocked { moved: 0 };
            }
            counter.value += more;
            counter.waiting.wake();
            Step::Done(Ok(WORD))
        })
    }

    fn can_read(&self, _: Process) -> bool {
        self.with(false, |counter| counter.value > 0)
    }

    fn can_write(&self, _: Process) -> bool {
        self.with(false, |counter| counter.value < LARGEST)
    }

    fn hear(&self, _: u32, joins: bool) -> Again {
        self.with((), |counter| counter.waiting.hear(joins));
        Again::WhenWoken
    }

    fn times_changed(&self) -> u32 {
        self.with(0, |counter| counter.waiting.times_woken())
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "event value={}", self.with(0, |counter| counter.value))
    }
}

impl Timer {
    pub fn new() -> Self {
        Self(Lock::new(Due::default()))
    }

    pub fn set(&self, first: Option<Deadline>, interval_ns: u64) {
        {
            let mut due = self.0.lock();
            due.at_ns = first.map(Deadline::ns);
            due.interval_ns = if first.is_some() { interval_ns } else { 0 };
        }
        WAIT_FOR_TIMERS.lock().wake();
    }

    pub fn follow_the_clock(&self, follows: bool) {
        self.0.lock().follows_the_clock = follows;
    }

    pub fn follows_the_clock(&self) -> bool {
        self.0.lock().follows_the_clock
    }

    pub fn interval_and_left_ns(&self) -> [u64; 2] {
        let Due { at_ns, interval_ns, .. } = *self.0.lock();
        [interval_ns, at_ns.map_or(0, |at| at.saturating_sub(timer::ns()).max(1))]
    }

    fn is_due(&self) -> bool {
        let at = self.0.lock().at_ns;
        at.is_some_and(|at| timer::ns() >= at)
    }

    fn take(&self) -> Option<u64> {
        let now = timer::ns();
        let mut due = self.0.lock();
        let at = due.at_ns.filter(|&at| now >= at)?;
        let count = (now - at).checked_div(due.interval_ns).map_or(1, |missed| missed + 1);
        due.at_ns = (due.interval_ns > 0).then(|| at + count * due.interval_ns);
        Some(count)
    }
}

impl File for Timer {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        if out.len() < WORD {
            return Step::Done(Err(Refusal::NotPossible));
        }
        match self.take() {
            Some(count) => {
                self.hear(0, false);
                write_word(out, count)
            }
            None => Step::Hearing { again: self.hear(0, by.wait == Wait::Join) },
        }
    }

    fn can_read(&self, _: Process) -> bool {
        self.is_due()
    }

    fn hear(&self, _: u32, joins: bool) -> Again {
        WAIT_FOR_TIMERS.lock().hear(joins);
        self.0.lock().at_ns.map_or(Again::WhenWoken, |at| Again::At(Deadline::at_ns(at)))
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        let Due { at_ns, interval_ns, .. } = *self.0.lock();
        write!(out, "timer at_ns={at_ns:?} interval_ns={interval_ns}")
    }
}
