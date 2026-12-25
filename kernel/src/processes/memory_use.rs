use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicI32, Ordering::Relaxed};

use capi::export;

use super::{MOST, Process};
use crate::log;
use crate::memory::space;

const NEVER: c_int = -1000;
const FIRST: c_int = 1000;

static CHANGES: [AtomicI32; MOST] = [const { AtomicI32::new(0) }; MOST];

pub fn start(process: Process) {
    CHANGES[process.slot()].store(0, Relaxed);
}

pub fn change(process: Process) -> c_int {
    CHANGES[process.slot()].load(Relaxed)
}

pub fn set_change(process: Process, change: c_int) {
    CHANGES[process.slot()].store(change.clamp(NEVER, FIRST), Relaxed);
}

/// The process with the highest score is ended first when no memory is left.
pub fn score(process: Process) -> Option<i64> {
    const PAGES_PER_STEP: i64 = 256;
    let change = change(process);
    (!process.has_ended() && change > NEVER).then_some(())?;
    Some(space::working_set(process.root()).resident.cast_signed() + i64::from(change) * PAGES_PER_STEP)
}

pub fn end_the_largest() -> Option<c_int> {
    const KILL: c_int = 9;
    let own = Process::current();
    let others = Process::alive().filter(|&process| Some(process) != own);
    let scores = others.filter_map(|process| Some((process, score(process).filter(|&score| score >= 0)?)));
    let (largest, score) = scores.reduce(|most, next| if next.1 > most.1 { next } else { most })?;
    largest.kill_by(KILL);
    log!("[oom] reclaiming memory: killed pid {} (score {score} pages)", largest.id());
    Some(largest.id())
}

export! {
    fn app_oom(command: c_int, value: c_int) -> c_long {
        const SET_CHANGE: c_int = 0;
        const END_THE_LARGEST: c_int = 1;
        const SCORE: c_int = 2;
        let Some(process) = Process::current() else { return -1 };
        match command {
            SET_CHANGE => {
                set_change(process, value);
                0
            }
            END_THE_LARGEST => end_the_largest().map_or(-1, c_long::from),
            SCORE => Process::find(value).and_then(score).unwrap_or(-1),
            _ => -1,
        }
    }
}
