use core::ffi::c_int;
use core::sync::atomic::Ordering::*;

use capi::export;

use super::{Process, Stage, core_dump, exec, screen, threads, wait};
use crate::bindings::{app, flock_release_pid, pty_release_pid, registers};
use crate::signals::{self, Signal};
use crate::{descriptors, futex, mappings, task, window};

fn end(process: Process, code: c_int, signal: c_int) -> ! {
    futex::forget(task::current());
    if process.advance(Stage::Alive, Stage::Ended) {
        process.0.exit_code.store(code, Relaxed);
        process.0.end_signal.store(signal, Relaxed);
        descriptors::end(process);
        threads::stop_others(process);
        process.release_parent();
        wait::child_changed(process);
    }
    task::exit()
}

pub fn end_if_killed() {
    if let Some(process) = Process::current().filter(|process| process.is_killed()) {
        let signal = process.end_signal();
        end(process, if signal == 0 { 0 } else { 128 + signal }, signal);
    }
}

pub fn end_by_fault(registers: &registers) -> ! {
    const BAD_ACCESS: c_int = 11;
    const CODE_OF_NATIVE_PROGRAMS: c_int = 139;
    let Some(process) = Process::current() else { task::exit() };
    core_dump::write(process, registers);
    // SAFETY: the running task stays while it runs.
    let signal = unsafe { (*task::current()).lx_fault_signo };
    if process.is_linux() && signal > 0 {
        end(process, 128 + signal, signal);
    }
    end(process, CODE_OF_NATIVE_PROGRAMS, BAD_ACCESS);
}

pub fn release(process: Process) {
    // SAFETY: these take plain numbers.
    unsafe {
        flock_release_pid(process.id());
        pty_release_pid(process.id());
    }
    descriptors::end(process);
    threads::free_others(process);
    mappings::image::end(process);
    exec::forget(process);
    screen::forget(process);
    window::reset(process);
}

pub fn clean(process: Process) -> bool {
    if !process.is_at(Stage::Ended) {
        return !process.has_ended() || process.is_zombie();
    }
    if !threads::are_others_gone(process) || !process.advance(Stage::Ended, Stage::Leaving) {
        return false;
    }
    release(process);
    for child in process.children().filter(|child| !child.has_ended()) {
        if let Some(signal) = Signal::new(child.0.signal_when_parent_ends.load(Relaxed)) {
            signals::send(child, signal);
        }
    }
    wait::leave_result(process);
    true
}

export! {
    fn app_sys_exit(code: c_int) {
        if let Some(process) = Process::current() { end(process, code, process.end_signal()) }
    }
    fn app_note_kill_sig(signal: c_int) {
        if let Some(process) = Process::current() { process.0.end_signal.store(signal, Relaxed); }
    }
    fn app_kill_check() { end_if_killed() }
    fn app_reap(program: *mut app) -> c_int { Process::of(program).is_none_or(clean).into() }
}
