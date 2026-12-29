use core::ffi::{c_int, c_long};

use super::{Action, DEFAULT, NEVER_BLOCKED, Signal, Signals, action_of, own_task, pending, with};
use crate::processes::Process;
use crate::task::{PassesBack, Task};
use crate::user;

pub fn set_action(number: c_int, handler: u64, restorer: u64, flags: u32, blocks: Option<u64>) {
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

pub fn action_and_restorer(process: Process, signal: Signal) -> (Action, u64) {
    with(process, |signals| (*signals.action(signal), signals.restorer))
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

pub fn start(process: Process) {
    with(process, |signals| *signals = Signals::NONE);
    pending(process).store(0, super::Release);
}

pub fn start_task() {
    if let Some(task) = own_task() {
        (task.sig_pending, task.sig_blocked) = (0, 0);
        forget_handlers(task);
    }
}

fn forget_handlers(task: &mut Task) {
    (task.sig_in, task.sig_uctx, task.sig_alt_base, task.sig_alt_size) = (0, 0, 0, 0);
    task.passes_back = PassesBack::default();
}

/// `nohup` counts on it: what a program ignores, blocks and has not seen yet goes on to the one that replaces it.
pub fn go_on_to_next_program(process: Process) {
    with(process, |signals| {
        signals.actions.iter_mut().filter(|action| !action.is_ignored()).for_each(|action| *action = DEFAULT);
        (signals.restorer, signals.fault) = (0, None);
        signals.timers.go_on_to_next_program();
    });
    if let Some(task) = own_task() {
        forget_handlers(task);
    }
}

pub fn fork(child: Process, parent: Process) {
    let (actions, restorer) = with(parent, |signals| (signals.actions, signals.restorer));
    with(child, |signals| (signals.actions, signals.restorer) = (actions, restorer));
}

pub fn has_action(process: Process, signal: Signal) -> bool {
    action_of(process, signal).handler != 0
}

pub fn ignores_stops(parent: Process) -> bool {
    const ONLY_WHEN_CHILDREN_END: u32 = 1;
    action_of(parent, super::CHILD).flags & ONLY_WHEN_CHILDREN_END != 0
}

pub fn signal_set(number: c_int, handler: u64, restorer: u64) {
    set_action(number, handler, restorer, 0, None)
}

pub fn sigaction(number: c_int, handler: u64, restorer: u64, flags: u32) {
    set_action(number, handler, restorer, flags, None);
}

pub fn sigaltstack(start: u64, size: u64) -> c_long {
    const SMALLEST: u64 = 2048;
    let Some(task) = own_task() else { return -1 };
    if size != 0 && (size < SMALLEST || !user::is_range_ready(start, size)) {
        return -1;
    }
    (task.sig_alt_base, task.sig_alt_size) = if size == 0 { (0, 0) } else { (start, size) };
    0
}

pub fn all_pending() -> u64 {
    let of_task = own_task().map_or(0, |task| task.sig_pending);
    Process::current().map_or(0, |process| pending(process).load(super::Acquire) | of_task)
}
