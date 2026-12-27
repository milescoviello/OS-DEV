use core::ffi::{c_int, c_long};
use core::fmt::{self, Write};

use super::{MOST, Process};
use crate::lock::Lock;
use crate::{descriptors, mappings};

const UNLIMITED: u64 = u64::MAX;

/// The numbers are those that programs pass.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    ProcessorTime = 0,
    FileSize = 1,
    Data = 2,
    Core = 4,
    Processes = 6,
    Files = 7,
    LockedMemory = 8,
    Memory = 9,
}

const ALL: [(Limit, &str); 8] = [
    (Limit::Memory, "RLIMIT_AS"),
    (Limit::Data, "RLIMIT_DATA"),
    (Limit::Processes, "RLIMIT_NPROC"),
    (Limit::Files, "RLIMIT_NOFILE"),
    (Limit::ProcessorTime, "RLIMIT_CPU"),
    (Limit::FileSize, "RLIMIT_FSIZE"),
    (Limit::LockedMemory, "RLIMIT_MEMLOCK"),
    (Limit::Core, "RLIMIT_CORE"),
];
const LINUX_NAMES: [(&str, &str); 16] = [
    ("cpu time", "seconds"),
    ("file size", "bytes"),
    ("data size", "bytes"),
    ("stack size", "bytes"),
    ("core file size", "bytes"),
    ("resident set", "bytes"),
    ("processes", "processes"),
    ("open files", "files"),
    ("locked memory", "bytes"),
    ("address space", "bytes"),
    ("file locks", "locks"),
    ("pending signals", "signals"),
    ("msgqueue size", "bytes"),
    ("nice priority", ""),
    ("realtime priority", ""),
    ("realtime timeout", "us"),
];
const PLACES: usize = LINUX_NAMES.len();

#[derive(Clone, Copy)]
struct Limits {
    now: [u64; PLACES],
    highest: [u64; PLACES],
}

impl Limits {
    const NONE: Self = Self { now: [UNLIMITED; PLACES], highest: [UNLIMITED; PLACES] };
}

pub enum NotSet {
    Wrong,
    TooHigh,
}

static LIMITS: [Lock<Limits>; MOST] = [const { Lock::new(Limits::NONE) }; MOST];

fn limits(process: Process) -> &'static Lock<Limits> {
    &LIMITS[process.slot()]
}

fn known(number: c_int) -> Option<Limit> {
    ALL.iter().map(|(limit, _)| *limit).find(|limit| *limit as c_int == number)
}

pub fn get(process: Process, limit: Limit) -> u64 {
    limits(process).lock().now[limit as usize]
}

pub fn set(process: Process, limit: Limit, value: u64) -> u64 {
    core::mem::replace(&mut limits(process).lock().now[limit as usize], if value == 0 { UNLIMITED } else { value })
}

pub fn start(process: Process) {
    *limits(process).lock() = Limits::NONE;
}

fn of_this_kernel(place: usize) -> u64 {
    const STACK: usize = 3;
    const PROCESSES: usize = Limit::Processes as usize;
    const FILES: usize = Limit::Files as usize;
    match place {
        STACK => mappings::STACK.end - mappings::STACK.start,
        PROCESSES => MOST as u64,
        FILES => descriptors::MOST as u64,
        _ => UNLIMITED,
    }
}

pub fn both(process: Process, number: c_int) -> Option<[u64; 2]> {
    let place = usize::try_from(number).ok().filter(|&place| place < PLACES)?;
    let limits = limits(process).lock();
    Some([limits.now[place], limits.highest[place]].map(|limit| limit.min(of_this_kernel(place))))
}

pub fn set_both(process: Process, number: c_int, [now, highest]: [u64; 2]) -> Result<(), NotSet> {
    let place = usize::try_from(number).ok().filter(|&place| place < PLACES && now <= highest).ok_or(NotSet::Wrong)?;
    if highest > of_this_kernel(place) {
        return Err(NotSet::TooHigh);
    }
    let mut limits = limits(process).lock();
    (limits.now[place], limits.highest[place]) = (now, highest);
    Ok(())
}

pub fn fork(child: Process, parent: Process) {
    let copy = *limits(parent).lock();
    *limits(child).lock() = copy;
}

fn print_for_linux(process: Process, out: &mut impl Write) -> fmt::Result {
    writeln!(out, "{:<26}{:<21}{:<21}{:<10}", "Limit", "Soft Limit", "Hard Limit", "Units")?;
    (0..).zip(LINUX_NAMES).try_for_each(|(number, (name, unit))| {
        write!(out, "Max {name:<22}")?;
        for limit in both(process, number).unwrap_or([UNLIMITED; 2]) {
            match limit {
                UNLIMITED => write!(out, "{:<21}", "unlimited")?,
                limit => write!(out, "{limit:<21}")?,
            }
        }
        writeln!(out, "{unit:<10}")
    })
}

pub fn print(process: Process, out: &mut impl Write) -> fmt::Result {
    if process.is_linux() {
        return print_for_linux(process, out);
    }
    writeln!(out, "Limit           Value")?;
    ALL.iter().try_for_each(|(limit, name)| match get(process, *limit) {
        UNLIMITED => writeln!(out, "{name:<16}unlimited"),
        value => writeln!(out, "{name:<16}{value}"),
    })
}

pub fn setrlimit(number: c_int, value: u64) -> c_int {
    let done = Process::current().zip(known(number)).map(|(process, limit)| set(process, limit, value));
    if done.is_some() { 0 } else { -1 }
}

pub fn getrlimit(number: c_int) -> u64 {
    Process::current().zip(known(number)).map_or(UNLIMITED, |(process, limit)| get(process, limit))
}

pub fn prlimit(id: c_int, number: c_int, value: u64, changes: c_int) -> c_long {
    let Some((process, limit)) = Process::find_or_current(id).zip(known(number)) else { return -1 };
    let before = get(process, limit);
    if changes != 0 {
        set(process, limit, value);
    }
    before.cast_signed()
}
