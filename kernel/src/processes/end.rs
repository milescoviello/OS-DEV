use core::ffi::c_int;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering::*};

use super::{MOST, Process, Stage, core_dump, ended_at, exec, run, screen, threads, wait};
use crate::cpu::Registers;
use crate::ipc::{file_lock, keyed, terminal};
use crate::linux_calls::record;
use crate::signals::{self, Signal};
use crate::task::Task;
use crate::{descriptors, futex, mappings, task, window};

fn end(process: Process, code: c_int, signal: c_int) -> ! {
    futex::forget(task::current());
    if process.advance(Stage::Alive, Stage::Ended) {
        process.0.exit_code.store(code, Relaxed);
        process.0.end_signal.store(signal, Relaxed);
        descriptors::end(process);
        threads::stop_others(process);
        threads::release_all_locks(process);
        process.release_parent();
        let is_waited_for = wait::is_waited_for(process);
        wait::child_changed(process);
        call_cleaner(!is_waited_for);
    }
    task::exit()
}

static CLEANER: AtomicPtr<Task> = AtomicPtr::new(null_mut());
static IS_URGENT: AtomicBool = AtomicBool::new(false);

pub fn call_cleaner(is_urgent: bool) {
    IS_URGENT.fetch_or(is_urgent, AcqRel);
    let cleaner = CLEANER.load(Acquire);
    if !cleaner.is_null() {
        // SAFETY: the cleaner never ends.
        unsafe { task::wake(cleaner) };
    }
}

/// A parent that waits for its child cleans up after it by itself, and is faster than a third task between them. Others
/// hear of the end only after this.
pub fn clean_up_forever() {
    const TIME_FOR_THE_PARENT_MS: u64 = 2;
    CLEANER.store(task::current(), Release);
    loop {
        if !IS_URGENT.swap(false, AcqRel) {
            task::sleep_until_woken(TIME_FOR_THE_PARENT_MS);
        }
        let ended = || (0..MOST).filter_map(ended_at).filter(|&process| !run::cleans_up_after(process));
        ended().for_each(|process| {
            clean(process);
        });
        if ended().next().is_some() {
            wait::wait_until_off_its_cpu(|| ended().any(threads::are_gone));
        } else {
            task::block();
        }
    }
}

impl Process {
    pub fn exit(self, code: c_int) -> ! {
        end(self, code, self.end_signal())
    }

    pub fn end_by_signal(self, signal: c_int) -> ! {
        end(self, 128 + signal, signal)
    }
}

pub fn end_if_killed() {
    if let Some(process) = Process::current().filter(|process| process.is_killed()) {
        let signal = process.end_signal();
        end(process, if signal == 0 { 0 } else { 128 + signal }, signal);
    }
}

pub fn end_by_fault(registers: &Registers) -> ! {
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
    file_lock::flock_release_pid(process.id());
    keyed::end_process(process.id());
    terminal::release_of(process.id());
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
    if !threads::leave(process) {
        return false;
    }
    record::ENDS.measure(|| release(process));
    for child in process.children().filter(|child| !child.has_ended()) {
        if let Some(signal) = Signal::new(child.signal_when_parent_ends()) {
            signals::send_or_end(child, signal);
        }
    }
    wait::leave_result(process);
    true
}

pub fn clean_up() {
    for process in (0..MOST).filter_map(ended_at) {
        clean(process);
    }
}
