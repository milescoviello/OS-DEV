use core::ffi::c_int;
use core::fmt;
use core::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};

use super::{name, path_argument};
use crate::cpu::{self, Registers};
use crate::processes::{Name, Process};
use crate::{log, task, timer, user};

const KEPT: usize = 4096;
const NUMBERS: usize = 512;
const LONGEST_PATH: usize = 56;
const IN_PROGRESS: u64 = 0xB10C_EDB1_0CED_B10C;

struct Call {
    number: AtomicU32,
    task: AtomicI32,
    process: AtomicI32,
    order: AtomicU64,
    arguments: [AtomicU64; 3],
    result: AtomicU64,
    path: Name<LONGEST_PATH>,
}

pub struct Work {
    name: &'static str,
    times: AtomicU64,
    cycles: AtomicU64,
}

struct Counts {
    all: [AtomicU64; NUMBERS],
    at_last_look: [AtomicU64; NUMBERS],
}

static CALLS: [Call; KEPT] = [const { Call::new() }; KEPT];
static MADE: AtomicU64 = AtomicU64::new(0);
static TIMES: Counts = Counts::new();
static CYCLES: Counts = Counts::new();
pub static PAGE_FAULTS: Work = Work::new("(page faults)");
pub static ENDS: Work = Work::new("(ends of processes)");
static FATAL_PROCESS: AtomicI32 = AtomicI32::new(0);
static FATAL_SIGNAL: AtomicI32 = AtomicI32::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Of {
    Everyone,
    Process(c_int),
    Task(c_int),
}

impl Call {
    const fn new() -> Self {
        Self {
            number: AtomicU32::new(0),
            task: AtomicI32::new(0),
            process: AtomicI32::new(0),
            order: AtomicU64::new(u64::MAX),
            arguments: [const { AtomicU64::new(0) }; 3],
            result: AtomicU64::new(0),
            path: Name::new(),
        }
    }

    fn is_of(&self, of: Of) -> bool {
        match of {
            Of::Everyone => true,
            Of::Process(id) => self.process.load(Relaxed) == id,
            Of::Task(id) => self.task.load(Relaxed) == id,
        }
    }
}

impl fmt::Display for Call {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [a, b, c] = self.arguments.each_ref().map(|argument| argument.load(Relaxed));
        let name = name(self.number.load(Relaxed) as usize);
        write!(f, "t{} {name}({a:#x}, {b:#x}, {c:#x}) = ", self.task.load(Relaxed))?;
        match self.result.load(Relaxed) {
            IN_PROGRESS => f.write_str("(not back yet)")?,
            result if result.cast_signed() < 0 => write!(f, "{}", result.cast_signed())?,
            result => write!(f, "{result:#x}")?,
        }
        let path = self.path.get();
        if path.is_empty() { Ok(()) } else { write!(f, "  \"{}\"", path.escape_ascii()) }
    }
}

impl Work {
    const fn new(name: &'static str) -> Self {
        Self { name, times: AtomicU64::new(0), cycles: AtomicU64::new(0) }
    }

    pub fn measure<R>(&self, work: impl FnOnce() -> R) -> R {
        let start = cpu::time_stamp();
        let result = work();
        self.cycles.fetch_add(cpu::time_stamp().saturating_sub(start), Relaxed);
        self.times.fetch_add(1, Relaxed);
        result
    }
}

impl Counts {
    const fn new() -> Self {
        Self { all: [const { AtomicU64::new(0) }; NUMBERS], at_last_look: [const { AtomicU64::new(0) }; NUMBERS] }
    }

    fn add(&self, number: usize, more: u64) {
        if let Some(count) = self.all.get(number) {
            count.fetch_add(more, Relaxed);
        }
    }

    fn since_last_look(&self) -> [u64; NUMBERS] {
        core::array::from_fn(|number| {
            let now = self.all[number].load(Relaxed);
            now.saturating_sub(self.at_last_look[number].swap(now, Relaxed))
        })
    }

    fn print_largest(&self, title: &str, unit: &str, divisor: u64, most: usize) {
        let mut counts = self.since_last_look();
        log!("[linux] {title} since the last look: {}{unit}", counts.iter().sum::<u64>() / divisor);
        for _ in 0..most {
            let Some((number, count)) = counts.iter_mut().enumerate().max_by_key(|(_, count)| **count) else { return };
            if *count > 0 {
                log!("[linux]   {} {}{unit}", name(number), core::mem::take(count) / divisor);
            }
        }
    }
}

pub fn start(process: Process, registers: &Registers) -> u64 {
    let order = MADE.fetch_add(1, Relaxed);
    let number = registers.rax as usize;
    TIMES.add(number, 1);
    let call = &CALLS[order as usize % KEPT];
    call.order.store(order, Relaxed);
    call.number.store(number as u32, Relaxed);
    call.task.store(task::id(), Relaxed);
    call.process.store(process.id(), Relaxed);
    for (place, argument) in call.arguments.iter().zip([registers.rdi, registers.rsi, registers.rdx]) {
        place.store(argument, Relaxed);
    }
    call.result.store(IN_PROGRESS, Relaxed);
    let path = path_argument(number).and_then(|at| user::text([registers.rdi, registers.rsi][at], 4096));
    call.path.set(path.as_deref().unwrap_or_default());
    order
}

pub fn end(order: u64, number: usize, result: u64, cycles: u64) {
    CYCLES.add(number, cycles);
    let call = &CALLS[order as usize % KEPT];
    if call.order.load(Relaxed) == order {
        call.result.store(result, Relaxed);
    }
}

pub fn count_made() -> u64 {
    MADE.load(Relaxed)
}

fn recent() -> impl DoubleEndedIterator<Item = &'static Call> {
    let end = count_made();
    (end.saturating_sub(KEPT as u64)..end).map(|order| &CALLS[order as usize % KEPT])
}

pub fn print_recent(why: &str, of: Of, most: usize) {
    const USUAL: usize = 96;
    let most = match (most, of) {
        (0, Of::Everyone) => USUAL,
        (0, _) => KEPT,
        _ => most,
    };
    let kept = recent().filter(|call| call.is_of(of)).count();
    match of {
        Of::Everyone => log!("[linux] the last calls before {why}:"),
        Of::Process(id) => log!("[linux] the last calls of pid {id} before {why}:"),
        Of::Task(id) => log!("[linux] the last calls of thread {id} before {why}:"),
    }
    for call in recent().filter(|call| call.is_of(of)).skip(kept.saturating_sub(most)) {
        log!("   {call}");
    }
}

pub fn print_changes_of_memory(address: u64) {
    const MAP: u32 = 9;
    const PROTECT: u32 = 10;
    const UNMAP: u32 = 11;
    const RESIZE: u32 = 25;
    const ADVISE: u32 = 28;
    const MOST: usize = 24;
    let is_about = |call: &&Call| {
        let [start, len] = [0, 1].map(|at| call.arguments[at].load(Relaxed));
        let result = call.result.load(Relaxed);
        let is_in = |start: u64| (start..start.saturating_add(len)).contains(&address);
        let is_mapped_there = result != IN_PROGRESS && result.cast_signed() > 0 && is_in(result);
        matches!(call.number.load(Relaxed), MAP | PROTECT | UNMAP | RESIZE | ADVISE)
            && (start != 0 && is_in(start) || is_mapped_there)
    };
    log!("[linux] {} of the kept calls changed the memory at {address:#x}:", recent().filter(is_about).count());
    recent().filter(is_about).take(MOST).for_each(|call| log!("   {call}"));
}

pub fn note_fatal_signal(process: c_int, signal: c_int) {
    FATAL_PROCESS.store(process, Relaxed);
    FATAL_SIGNAL.store(signal, Relaxed);
}

pub fn log_largest(most: usize) {
    TIMES.print_largest("calls", "", 1, most);
    CYCLES.print_largest("time in calls", " ms", timer::cycles_per_ms().max(1), most);
}

pub fn print_totals(out: &mut dyn fmt::Write) -> fmt::Result {
    let cycles_per_us = (timer::cycles_per_ms() / 1000).max(1);
    writeln!(out, "{:<24}{:>12}{:>16}", "CALL", "TIMES", "MICROSECONDS")?;
    for work in [&PAGE_FAULTS, &ENDS] {
        let (times, cycles) = (work.times.load(Relaxed), work.cycles.load(Relaxed));
        writeln!(out, "{:<24}{times:>12}{:>16}", work.name.replace(' ', "_"), cycles / cycles_per_us)?;
    }
    for (number, (times, cycles)) in TIMES.all.iter().zip(&CYCLES.all).enumerate() {
        let (times, cycles) = (times.load(Relaxed), cycles.load(Relaxed));
        if times > 0 {
            writeln!(out, "{:<24}{times:>12}{:>16}", name(number), cycles / cycles_per_us)?;
        }
    }
    Ok(())
}

pub fn fatal_signal() -> Option<(c_int, c_int)> {
    let signal = FATAL_SIGNAL.load(Relaxed);
    (signal != 0).then(|| (FATAL_PROCESS.load(Relaxed), signal))
}
