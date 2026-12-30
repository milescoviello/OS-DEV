use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, Ordering::*};

pub mod last_log;
pub mod selftest;

use crate::lock::Lock;
use crate::memory::flush;
use crate::{display, serial, task, text_screen, timer};

const LOG_SIZE: usize = 1 << 18;
const MOST_LINES: usize = 4096;
const NOBODY: i32 = i32::MIN;
/// The holder always goes on, so this ends the wait only when its CPU stands still. Then mixed lines are better than a
/// lost fault report.
const MOST_MS: u64 = 5000;
/// Before the clock runs, only the number of tries ends the wait.
const TRIES_WITHOUT_CLOCK: u32 = 40_000_000;

static HOLDER: AtomicI32 = AtomicI32::new(NOBODY);
static LOST_TURNS: AtomicU32 = AtomicU32::new(0);
static IS_PANICKING: AtomicBool = AtomicBool::new(false);
static PANIC_LOCK_TRIES: AtomicU32 = AtomicU32::new(0);

static USES_FRAMEBUFFER: AtomicBool = AtomicBool::new(false);
static DESKTOP_OWNS_SCREEN: AtomicBool = AtomicBool::new(false);

static LOG: [AtomicU8; LOG_SIZE] = [const { AtomicU8::new(0) }; LOG_SIZE];
static LOGGED: AtomicU32 = AtomicU32::new(0);
static LINES: [Line; MOST_LINES] = [const { Line { start: AtomicU32::new(0), ns: AtomicU64::new(0) } }; MOST_LINES];
static LINES_STARTED: AtomicU32 = AtomicU32::new(0);

struct Line {
    start: AtomicU32,
    ns: AtomicU64,
}

struct Later {
    bytes: [u8; 512],
    len: usize,
    printed: usize,
}

static LATER: Lock<Later> = Lock::new(Later { bytes: [0; 512], len: 0, printed: 0 });

impl Later {
    fn add(&mut self, text: &[u8]) -> bool {
        let Some(room) = self.bytes.get_mut(self.len..self.len + text.len()) else { return false };
        room.copy_from_slice(text);
        self.len += text.len();
        true
    }

    fn next(&mut self) -> Option<u8> {
        if self.printed == self.len {
            (self.len, self.printed) = (0, 0);
            return None;
        }
        self.printed += 1;
        Some(self.bytes[self.printed - 1])
    }
}

fn put_what_waits() {
    loop {
        let Some(byte) = LATER.lock().next() else { return };
        put(byte);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Holder,
    InterruptsHolder,
    HasNoTurn,
}

/// The holder is a task, not a core, so that interrupts can stay on: a line takes about 7 ms to send. What a handler
/// that interrupts the holder has to say waits until the line is whole. The holder is not preempted, because every CPU
/// can be busy with a task that waits for it with interrupts off.
struct Turn {
    role: Role,
}

impl Turn {
    fn take() -> Self {
        if IS_PANICKING.load(Relaxed) {
            PANIC_LOCK_TRIES.fetch_add(1, Relaxed);
            return Self { role: Role::HasNoTurn };
        }
        let task = task::id();
        let role = match () {
            () if is_held_by(task) => Role::InterruptsHolder,
            () if take_for(task) || wait_for_turn(task) => Role::Holder,
            () => Role::HasNoTurn,
        };
        Self { role }
    }
}

fn take_for(task: i32) -> bool {
    HOLDER.compare_exchange(NOBODY, task, Acquire, Relaxed).is_ok()
}

fn wait_for_turn(task: i32) -> bool {
    let cycles_per_ms = timer::cycles_per_ms();
    let is_over = timer::time_limit(MOST_MS, cycles_per_ms);
    let mut tries = 0;
    while !take_for(task) {
        tries += 1;
        let gives_up = if cycles_per_ms == 0 { tries == TRIES_WITHOUT_CLOCK } else { is_over() };
        if gives_up {
            LOST_TURNS.fetch_add(1, Relaxed);
            return false;
        }
        flush::spin();
    }
    true
}

pub fn is_held_by(task: i32) -> bool {
    HOLDER.load(Relaxed) == task
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut is_holder = self.role == Role::Holder;
        while is_holder {
            put_what_waits();
            HOLDER.store(NOBODY, Release);
            is_holder = LATER.lock().len > 0 && take_for(task::id());
        }
    }
}

impl Write for Turn {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.role != Role::InterruptsHolder || !LATER.lock().add(text.as_bytes()) {
            text.bytes().for_each(put);
        }
        Ok(())
    }
}

fn log(byte: u8) {
    let index = LOGGED.fetch_add(1, Relaxed) as usize;
    if index == 0 || LOG[(index - 1) % LOG_SIZE].load(Relaxed) == b'\n' {
        let line = &LINES[LINES_STARTED.fetch_add(1, Relaxed) as usize % MOST_LINES];
        line.start.store(index as u32, Relaxed);
        line.ns.store(timer::ns(), Relaxed);
    }
    LOG[index % LOG_SIZE].store(byte, Relaxed);
    last_log::keep(byte);
}

fn put(byte: u8) {
    if !USES_FRAMEBUFFER.load(Relaxed) {
        text_screen::put(byte);
    } else if !DESKTOP_OWNS_SCREEN.load(Relaxed) {
        display::console::put(byte);
    }
    log(byte);
    if byte == b'\n' {
        serial::put(b'\r');
    }
    serial::put(byte);
}

#[cfg(test)]
pub fn print(_: fmt::Arguments) {}

#[cfg(not(test))]
pub fn print(arguments: fmt::Arguments) {
    let _ = Turn::take().write_fmt(arguments);
}

#[macro_export]
macro_rules! log {
    ($($arguments:tt)*) => {
        $crate::console::print(format_args!("{}\n", format_args!($($arguments)*)))
    };
}

pub fn recent(most: usize) -> impl Iterator<Item = u8> {
    let end = LOGGED.load(Relaxed) as usize;
    let len = end.min(LOG_SIZE).min(most);
    (end - len..end).map(|index| LOG[index % LOG_SIZE].load(Relaxed))
}

pub fn recent_lines() -> impl Iterator<Item = (u64, impl Iterator<Item = u8>)> {
    let end = LOGGED.load(Relaxed);
    let first = end.saturating_sub(LOG_SIZE as u32);
    let started = LINES_STARTED.load(Relaxed) as usize;
    let lines = (started.saturating_sub(MOST_LINES)..started).map(|line| &LINES[line % MOST_LINES]);
    let byte = |index: u32| LOG[index as usize % LOG_SIZE].load(Relaxed);
    let starts = lines.map(|line| (line.start.load(Relaxed), line.ns.load(Relaxed)));
    let whole = starts.filter(move |&(start, _)| start >= first && byte(start) != b'\n');
    whole.map(move |(start, ns)| (ns, (start..end).map(byte).take_while(|&byte| byte != b'\n')))
}

#[cfg(test)]
pub fn add_to_log(line: &[u8]) {
    let end = (line.last() != Some(&b'\n')).then_some(b'\n');
    line.iter().copied().chain(end).for_each(log);
}

pub fn start_panic() {
    IS_PANICKING.store(true, Relaxed);
    serial::send_all_now();
    put_what_waits();
}

pub fn is_panicking() -> bool {
    IS_PANICKING.load(Relaxed)
}

pub fn refused_turns() -> u32 {
    PANIC_LOCK_TRIES.load(Relaxed)
}

pub fn show_on_screen() {
    DESKTOP_OWNS_SCREEN.store(false, Relaxed);
}

pub fn leave_screen() {
    DESKTOP_OWNS_SCREEN.store(true, Relaxed);
}

pub fn start() {
    serial::start();
    text_screen::start();
}

pub fn use_framebuffer() {
    USES_FRAMEBUFFER.store(true, Relaxed);
}

pub fn write(text: &[u8]) {
    for line in text.split_inclusive(|&byte| byte == b'\n') {
        let _turn = Turn::take();
        line.iter().copied().for_each(put);
    }
}
