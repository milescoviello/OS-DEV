use core::ffi::{c_int, c_long};
use core::fmt::{self, Write};

use capi::export;

use super::{MOST, Process};
use crate::bindings::app;
use crate::lock::Lock;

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
const PLACES: usize = Limit::Memory as usize + 1;

type Limits = [u64; PLACES];

static LIMITS: [Lock<Limits>; MOST] = [const { Lock::new([UNLIMITED; PLACES]) }; MOST];

fn limits(process: Process) -> &'static Lock<Limits> {
    &LIMITS[process.slot()]
}

fn known(number: c_int) -> Option<Limit> {
    ALL.iter().map(|(limit, _)| *limit).find(|limit| *limit as c_int == number)
}

/// `u64::MAX` if there is none.
pub fn get(process: Process, limit: Limit) -> u64 {
    limits(process).lock()[limit as usize]
}

/// Like the C did, 0 also means that there is no limit.
pub fn set(process: Process, limit: Limit, value: u64) -> u64 {
    core::mem::replace(&mut limits(process).lock()[limit as usize], if value == 0 { UNLIMITED } else { value })
}

pub fn start(process: Process) {
    *limits(process).lock() = [UNLIMITED; PLACES];
}

pub fn fork(child: Process, parent: Process) {
    let copy = *limits(parent).lock();
    *limits(child).lock() = copy;
}

pub fn print(process: Process, out: &mut impl Write) -> fmt::Result {
    writeln!(out, "Limit           Value")?;
    ALL.iter().try_for_each(|(limit, name)| match get(process, *limit) {
        UNLIMITED => writeln!(out, "{name:<16}unlimited"),
        value => writeln!(out, "{name:<16}{value}"),
    })
}

export! {
    fn limits_core(program: *mut app) -> u64 { Process::of(program).map_or(0, |process| get(process, Limit::Core)) }
    fn limits_processes(program: *mut app) -> u64 {
        Process::of(program).map_or(0, |process| get(process, Limit::Processes))
    }
    fn app_setrlimit(number: c_int, value: u64) -> c_int {
        let done = Process::current().zip(known(number)).map(|(process, limit)| set(process, limit, value));
        if done.is_some() { 0 } else { -1 }
    }
    fn app_getrlimit(number: c_int) -> u64 {
        Process::current().zip(known(number)).map_or(UNLIMITED, |(process, limit)| get(process, limit))
    }
    fn app_prlimit(id: c_int, number: c_int, value: u64, changes: c_int) -> c_long {
        let Some((process, limit)) = Process::find_or_current(id).zip(known(number)) else { return -1 };
        let before = get(process, limit);
        if changes != 0 {
            set(process, limit, value);
        }
        before.cast_signed()
    }
}
