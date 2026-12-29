use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, Ordering::*};

use super::{MOST, Process, Stage, activity, end, names, report, start, threads, wait};
use crate::futex;
use crate::linux_calls::record::{self, Of};
use crate::memory::frames;
use crate::{log, task};

const TIMED_OUT: c_int = -2;
const LOST: c_int = -3;

static IS_WAITING: AtomicBool = AtomicBool::new(false);

/// The exit code of a program without a parent is only in the table, and is gone once somebody cleans up after it.
pub fn cleans_up_after(process: Process) -> bool {
    IS_WAITING.load(Acquire) && wait::parent_of(process).is_none()
}

fn log_everything(why: &str, calls: usize) {
    for process in Process::all() {
        let title = names(process).title.get();
        let has_ended = if process.has_ended() { ", which has ended" } else { "" };
        log!("[runsync] pid {} '{}'{has_ended}", process.id(), title.escape_ascii());
        report::log_threads(process);
    }
    futex::log_waiting();
    record::print_recent(why, Of::Everyone, calls);
}

/// Reads the result before the process is taken off the table, because another one can get its place at once.
fn take_result(process: Process) -> Option<c_int> {
    if !threads::are_gone(process) {
        return None;
    }
    let code = process.0.exit_code.load(Relaxed);
    end::clean(process).then_some(code)
}

fn wait_for(process: Process, most_ms: u64) -> c_int {
    const STEP_MS: u64 = 5;
    const REPORT_EVERY_MS: u64 = 60_000;
    let id = process.id();
    let mut faults_before = None;
    for waited in (0..most_ms).step_by(STEP_MS as usize) {
        if process.id() != id || !process.is_used() {
            return LOST;
        }
        if let Some(code) = take_result(process) {
            return code;
        }
        Process::all().filter(|&other| other != process && other.is_at(Stage::Ended)).for_each(|other| {
            end::clean(other);
        });
        task::sleep_ms(STEP_MS);
        if waited == 0 || !waited.is_multiple_of(REPORT_EVERY_MS) {
            continue;
        }
        let faults = Process::all().map(|process| activity(process).faults()).sum::<u64>();
        let (seconds, free, count) = (waited / 1000, frames::bytes_free() >> 10, Process::all().count());
        log!("[runsync] t={seconds}s free={free}K apps={count} faults={faults}");
        if faults_before.replace(faults) == Some(faults) {
            log!("[runsync] no page fault in 60 s. Every thread, and what it waits for:");
            log_everything("the stall", 220);
        }
    }
    log_everything("the sync run timing out", 32);
    TIMED_OUT
}

fn run(start: impl FnOnce() -> Option<Process>, most_ms: u64) -> Option<c_int> {
    IS_WAITING.store(true, Release);
    let code = start().map(|process| wait_for(process, most_ms));
    IS_WAITING.store(false, Release);
    end::call_cleaner(true);
    code
}

pub fn run_embedded(name: &[u8], argument: &[u8], most_ms: u64) -> Option<c_int> {
    run(|| start::embedded(name, argument, None), most_ms)
}

pub fn run_linux(path: &[u8], arguments: &[&[u8]], most_ms: u64) -> c_int {
    run(|| start::linux(path, arguments), most_ms).unwrap_or_else(|| {
        log!(
            "[runsync] {} WOULD NOT START: {} of {MOST} process slots in use, {}K free. What it prints is missing \
             for that reason, and not because the thing it tests is broken",
            path.escape_ascii(),
            Process::all().count(),
            frames::bytes_free() >> 10
        );
        -1
    })
}
