use core::ffi::c_int;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::kinds::{Caller, FAILED, File, Step};
use crate::lock::Lock;
use crate::processes::Process;
use crate::task::Task;
use crate::timer::{self, Deadline};
use crate::wait::Waiters;

const WORD: usize = size_of::<u64>();
const LARGEST: u64 = i64::MAX as u64;

static READERS: Lock<Waiters> = Lock::new(Waiters::new());

/// Its value changes only while `READERS` is locked.
pub struct Event {
    value: AtomicU64,
    gives_one: bool,
}

#[derive(Clone, Copy, Default)]
struct Due {
    at_ms: Option<u64>,
    interval_ms: u64,
    follows_the_clock: bool,
}

pub struct Timer(Lock<Due>);

pub fn forget(task: *mut Task) {
    READERS.lock().forget(task);
}

fn write_word(out: &mut [u8], word: u64) -> Step {
    out[..WORD].copy_from_slice(&word.to_ne_bytes());
    Step::Done(Ok(WORD))
}

impl Event {
    pub fn new(value: u32, gives_one: bool) -> Self {
        Self { value: AtomicU64::new(value.into()), gives_one }
    }
}

impl File for Event {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        if out.len() < WORD {
            return FAILED;
        }
        let taken = {
            let mut readers = READERS.lock();
            readers.leave();
            let value = self.value.load(Relaxed);
            if value == 0 {
                readers.join_if(by.wait);
                return Step::Blocked { moved: 0 };
            }
            let taken = if self.gives_one { 1 } else { value };
            self.value.store(value - taken, Relaxed);
            taken
        };
        write_word(out, taken)
    }

    fn write(&self, _: Caller, data: &[u8]) -> Step {
        let Some(more) = data.first_chunk().map(|word| u64::from_ne_bytes(*word)) else { return FAILED };
        {
            let mut readers = READERS.lock();
            let Some(value) = self.value.load(Relaxed).checked_add(more).filter(|&value| value <= LARGEST) else {
                return FAILED;
            };
            self.value.store(value, Relaxed);
            readers.wake();
        }
        Step::Done(Ok(WORD))
    }

    fn can_read(&self, _: Process) -> bool {
        self.value.load(Relaxed) > 0
    }

    fn can_write(&self, _: Process) -> bool {
        self.value.load(Relaxed) < LARGEST
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "event value={}", self.value.load(Relaxed))
    }
}

impl Timer {
    pub fn new() -> Self {
        Self(Lock::new(Due::default()))
    }

    pub fn set(&self, delay_ms: i64, interval_ms: i64) {
        const LONGEST_INTERVAL: i64 = c_int::MAX as i64;
        let mut due = self.0.lock();
        due.at_ms =
            u64::try_from(delay_ms).ok().filter(|&delay| delay > 0).map(|delay| Deadline::after_ms(delay).at_ms());
        due.interval_ms = if due.at_ms.is_some() { interval_ms.clamp(0, LONGEST_INTERVAL) as u64 } else { 0 };
    }

    pub fn follow_the_clock(&self, follows: bool) {
        self.0.lock().follows_the_clock = follows;
    }

    pub fn follows_the_clock(&self) -> bool {
        self.0.lock().follows_the_clock
    }

    pub fn interval_ms(&self) -> u64 {
        self.0.lock().interval_ms
    }

    pub fn remaining_ms(&self) -> Option<u64> {
        self.0.lock().at_ms.map(|at| at.saturating_sub(timer::ms()))
    }

    fn take(&self) -> Option<u64> {
        let now = timer::ms();
        let mut due = self.0.lock();
        let at = due.at_ms.filter(|&at| now >= at)?;
        let count = (now - at).checked_div(due.interval_ms).map_or(1, |missed| missed + 1);
        due.at_ms = (due.interval_ms > 0).then(|| at + count * due.interval_ms);
        Some(count)
    }
}

impl File for Timer {
    fn read(&self, _: Caller, out: &mut [u8]) -> Step {
        const LONGEST_MS: u64 = 10;
        if out.len() < WORD {
            return FAILED;
        }
        match self.take() {
            Some(count) => write_word(out, count),
            None => Step::LookAgain { after_ms: self.remaining_ms().unwrap_or(LONGEST_MS).clamp(1, LONGEST_MS) },
        }
    }

    fn can_read(&self, _: Process) -> bool {
        self.remaining_ms() == Some(0)
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        let Due { at_ms, interval_ms, .. } = *self.0.lock();
        write!(out, "timer at_ms={at_ms:?} interval_ms={interval_ms}")
    }
}
