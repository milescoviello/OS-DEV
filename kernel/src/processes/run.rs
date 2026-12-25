use core::ffi::{c_char, c_int};
use core::sync::atomic::Ordering::Relaxed;

use capi::export;
use capi::memory::text;

use super::{MOST, Process, Stage, activity, end, names, report, start, threads};
use crate::bindings::{app_futex_dump, lx_trace_dump_last};
use crate::memory::frames;
use crate::{log, task};

const TIMED_OUT: c_int = -2;

fn log_everything(why: &core::ffi::CStr, calls: u64) {
    for process in Process::all() {
        let title = names(process).title.get();
        let has_ended = if process.has_ended() { ", which has ended" } else { "" };
        log!("[runsync] pid {} '{}'{has_ended}", process.id(), title.escape_ascii());
        report::log_threads(process);
    }
    // SAFETY: these print tables of plain numbers.
    unsafe {
        app_futex_dump();
        lx_trace_dump_last(why.as_ptr(), calls);
    }
}

/// Reads the result before the process is taken off the table, because another one can get its place at once.
fn take_result(process: Process) -> Option<c_int> {
    if !process.is_at(Stage::Ended) || !threads::are_others_gone(process) {
        return None;
    }
    let code = process.0.exit_code.load(Relaxed);
    end::clean(process).then_some(code)
}

/// For the tests that the kernel runs before there is a desktop, so nobody else cleans up behind programs.
fn wait_for(process: Process, most_ms: u64) -> c_int {
    const STEP_MS: u64 = 5;
    const REPORT_EVERY_MS: u64 = 60_000;
    let id = process.id();
    let mut faults_before = None;
    for waited in (0..most_ms).step_by(STEP_MS as usize) {
        if process.id() != id || !process.is_used() {
            return 0;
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
            log_everything(c"the stall", 220);
        }
    }
    log_everything(c"the sync run timing out", 32);
    TIMED_OUT
}

pub fn run_embedded(name: &[u8], most_ms: u64) -> Option<c_int> {
    start::embedded(name, b"", None).map(|process| wait_for(process, most_ms))
}

export! {
    unsafe fn app_run_linux_sync(
        path: *const c_char, arguments: *const *const c_char, count: c_int, most_ms: c_int,
    ) -> c_int {
        let arguments = super::exec::texts(arguments, count).unwrap_or_default();
        let Some(process) = start::linux(text(path), &arguments) else {
            log!(
                "[runsync] {} WOULD NOT START: {} of {MOST} process slots in use, {}K free. What it prints is missing \
                 for that reason, and not because the thing it tests is broken",
                text(path).escape_ascii(),
                Process::all().count(),
                frames::bytes_free() >> 10
            );
            return -1;
        };
        wait_for(process, u64::try_from(most_ms).unwrap_or(0))
    }
}
