use core::ffi::{c_int, c_long};

use capi::export;

use super::{DEFAULT, NEVER_BLOCKED, Signal, Signals, own_task, pending, with};
use crate::bindings::{app, task_t};
use crate::processes::Process;
use crate::user;

fn set_action(number: c_int, handler: u64, restorer: u64, flags: u32, blocks: Option<u64>) {
    let (Some(process), Some(signal)) = (Process::current(), Signal::new(number)) else { return };
    with(process, |signals| {
        let action = signals.action(signal);
        (action.handler, action.flags) = (handler, flags);
        if let Some(blocks) = blocks {
            action.blocks = blocks & !NEVER_BLOCKED;
        }
        if restorer != 0 {
            signals.restorer = restorer;
        }
    });
}

fn own_action(number: c_int) -> super::Action {
    match (Process::current(), Signal::new(number)) {
        (Some(process), Some(signal)) => super::action_of(process, signal),
        _ => DEFAULT,
    }
}

pub fn change_mask(how: c_int, set: u64) -> u64 {
    let Some(task) = own_task() else { return 0 };
    let before = task.sig_blocked;
    let wanted = match how {
        0 => before | set,
        1 => before & !set,
        2 => set,
        _ => before,
    };
    task.sig_blocked = wanted & !NEVER_BLOCKED;
    before
}

fn reset(process: Process) {
    with(process, |signals| *signals = Signals::NONE);
    pending(process).store(0, super::Release);
}

fn reset_task(task: &mut task_t) {
    (task.sig_in, task.sig_uctx, task.sig_pending, task.sig_blocked) = (0, 0, 0, 0);
    (task.sig_alt_base, task.sig_alt_size) = (0, 0);
}

export! {
    fn app_signal_set(number: c_int, handler: u64, restorer: u64) { set_action(number, handler, restorer, 0, None) }
    fn app_sigaction(number: c_int, handler: u64, restorer: u64, flags: u32) {
        set_action(number, handler, restorer, flags, None);
    }
    fn app_sigaction_full(number: c_int, handler: u64, restorer: u64, flags: u32, blocks: u64) {
        set_action(number, handler, restorer, flags, Some(blocks));
    }
    fn app_sig_handler_of(number: c_int) -> u64 { own_action(number).handler }
    fn app_sig_flags_of(number: c_int) -> u32 { own_action(number).flags }
    fn app_sig_mask_of(number: c_int) -> u64 { own_action(number).blocks }
    fn app_sig_restorer_of() -> u64 { Process::current().map_or(0, |process| with(process, |signals| signals.restorer)) }
    fn app_sigprocmask(how: c_int, set: u64) -> u64 { change_mask(how, set) }
    fn app_sigpending() -> u64 {
        let of_task = own_task().map_or(0, |task| task.sig_pending);
        Process::current().map_or(0, |process| pending(process).load(super::Acquire) | of_task)
    }
    fn app_sigaltstack(start: u64, size: u64) -> c_long {
        const SMALLEST: u64 = 2048;
        let Some(task) = own_task() else { return -1 };
        if size != 0 && (size < SMALLEST || !user::is_range_ready(start, size)) {
            return -1;
        }
        (task.sig_alt_base, task.sig_alt_size) = if size == 0 { (0, 0) } else { (start, size) };
        0
    }
    fn signals_handler(program: *mut app, number: c_int) -> u64 {
        match (Process::of(program), Signal::new(number)) {
            (Some(process), Some(signal)) => super::action_of(process, signal).handler,
            _ => 0,
        }
    }
    fn signals_reset(program: *mut app) {
        if let Some(process) = Process::of(program) { reset(process); }
    }
    fn signals_reset_task() {
        if let Some(task) = own_task() { reset_task(task); }
    }
    fn signals_fork(child: *mut app, parent: *mut app) {
        let (Some(child), Some(parent)) = (Process::of(child), Process::of(parent)) else { return };
        let (actions, restorer) = with(parent, |signals| (signals.actions, signals.restorer));
        reset(child);
        with(child, |signals| (signals.actions, signals.restorer) = (actions, restorer));
    }
}
