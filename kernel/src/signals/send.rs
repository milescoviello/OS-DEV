use core::ffi::{c_char, c_int, c_long};

use capi::export;

use super::*;
use crate::bindings::{app, task_state_t_TASK_DEAD};
use crate::processes::Process;
use crate::{log, task};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Done,
    EndsTheCaller,
    Kills,
}

/// Stopping and continuing act on the first task, and never reach a handler.
fn stop_or_continue(process: Process, signal: Signal, note: &str) -> bool {
    let main = process.main_task();
    match signal {
        CONTINUE => {
            // SAFETY: a process keeps its first task until it leaves the table.
            if let Some(main) = unsafe { main.as_mut() } {
                task::resume(main);
            }
        }
        STOP | STOP_FROM_TERMINAL => {
            log!("[app] pid {} STOPPED by signal {}{note}", process.id(), signal.number());
            // SAFETY: as above.
            unsafe { task::stop(main) };
        }
        _ => return false,
    }
    true
}

pub fn send(process: Process, signal: Signal) {
    if stop_or_continue(process, signal, "") || !with(process, |signals| signals.is_wanted(signal)) {
        return;
    }
    pending(process).fetch_or(signal.bit(), AcqRel);
    process.wake();
    for thread in process.threads() {
        // SAFETY: a thread stays allocated while it is in the table.
        unsafe {
            if (*thread).state != task_state_t_TASK_DEAD && !signal.is_in((*thread).sig_blocked) {
                task::wake(thread);
            }
        }
    }
}

pub fn send_with_value(process: Process, sent: Sent) -> Option<()> {
    if stop_or_continue(process, sent.signal, " (queued)") {
        return Some(());
    }
    let is_taken = with(process, |signals| match signals.action(sent.signal).handler {
        0 => sent.signal.is_in(signals.for_descriptor),
        _ => signals.queue.push(sent),
    });
    if !is_taken {
        return None;
    }
    pending(process).fetch_or(sent.signal.bit(), AcqRel);
    process.wake();
    Some(())
}

fn act_by_default(process: Process, signal: Signal, is_own: bool) -> Outcome {
    if !signal.ends_the_process() {
        Outcome::Done
    } else if is_own {
        Outcome::EndsTheCaller
    } else {
        process.kill_by(signal.number());
        Outcome::Kills
    }
}

fn raise(process: Process, signal: Signal) -> Outcome {
    let action = action_of(process, signal);
    if action.is_handled() {
        send(process, signal);
    }
    if action.handler != 0 {
        return Outcome::Done;
    }
    act_by_default(process, signal, Some(process) == Process::current())
}

fn raise_in_group(group: c_int, signal: Signal) -> Option<Outcome> {
    let own = Process::current();
    let mut has_any = false;
    for process in Process::alive().filter(|process| !process.is_zombie() && process.group() == group) {
        has_any = true;
        if Some(process) != own {
            raise(process, signal);
        }
    }
    let of_own = own.filter(|own| !own.has_ended() && own.group() == group).map(|own| raise(own, signal));
    has_any.then(|| if of_own == Some(Outcome::EndsTheCaller) { Outcome::EndsTheCaller } else { Outcome::Done })
}

fn raise_everywhere(signal: Signal) -> Option<Outcome> {
    const FIRST_PROCESS: c_int = 1;
    let own = Process::current();
    let others = Process::alive()
        .filter(|&process| !process.is_zombie() && Some(process) != own && process.id() != FIRST_PROCESS)
        .map(|process| raise(process, signal));
    (others.count() > 0).then_some(Outcome::Done)
}

fn find_task(process: Process, id: c_int) -> Option<*mut Task> {
    let main = process.main_task();
    let mut all = [main].into_iter().filter(|task| !task.is_null()).chain(process.threads());
    // SAFETY: a task stays allocated while it is in the table.
    all.find(|&task| unsafe { (*task).id } == id)
}

fn raise_for_task(process: Process, id: c_int, signal: Signal) -> Option<Outcome> {
    let task = find_task(process, id)?;
    // SAFETY: as in `find_task`.
    let found = unsafe { &*task };
    if found.state == task_state_t_TASK_DEAD {
        return None;
    }
    let action = action_of(process, signal);
    if action.is_handled() {
        pending_of(found).fetch_or(signal.bit(), AcqRel);
        // SAFETY: as in `find_task`.
        unsafe { task::wake(task) };
    }
    if action.handler != 0 {
        return Some(Outcome::Done);
    }
    Some(act_by_default(process, signal, core::ptr::eq(task, task::current())))
}

fn status(outcome: Option<Outcome>) -> c_int {
    match outcome {
        None => -1,
        Some(Outcome::Done) => 0,
        Some(Outcome::EndsTheCaller) => 1,
        Some(Outcome::Kills) => 2,
    }
}

fn first_for_descriptor(process: Process) -> Option<Signal> {
    let waiting = pending(process).load(Acquire);
    with(process, |signals| {
        let wanted = waiting & signals.for_descriptor;
        Signal::all().find(|&signal| signal.is_in(wanted) && signals.action(signal).handler == 0)
    })
}

export! {
    fn app_request_signal(program: *mut app, number: c_int) {
        if let (Some(process), Some(signal)) = (Process::of(program), Signal::new(number)) { send(process, signal); }
    }
    fn app_raise_signal_to(id: c_int, number: c_int) -> c_int {
        let Some(signal) = Signal::new(number) else { return -1 };
        status(match id {
            1.. => Process::find(id).map(|process| raise(process, signal)),
            0 => raise_in_group(Process::current().map_or(0, Process::group), signal),
            -1 => raise_everywhere(signal),
            _ => raise_in_group(id.wrapping_neg(), signal),
        })
    }
    fn app_raise_signal_to_thread(process: c_int, thread: c_int, number: c_int) -> c_int {
        let process = Process::find_or_current(process.max(0));
        let (Some(process), Some(signal)) = (process, Signal::new(number)) else { return -1 };
        status(raise_for_task(process, thread, signal))
    }
    fn app_sigqueue(id: c_int, number: c_int, value: u64) -> c_int {
        const SENT_WITH_VALUE: i32 = -1;
        let (Some(process), Some(signal)) = (Process::find_or_current(id), Signal::new(number)) else { return -1 };
        let sent = Sent { signal, code: SENT_WITH_VALUE, value };
        if send_with_value(process, sent).is_some() { 0 } else { -1 }
    }
    fn app_signalfd(wanted: u32) -> c_long {
        let Some(process) = Process::current() else { return -1 };
        with(process, |signals| signals.for_descriptor |= Set::from(wanted));
        0
    }
    fn app_sigfd_ready(program: *mut app) -> c_int {
        Process::of(program).is_some_and(|process| first_for_descriptor(process).is_some()).into()
    }
}

export! {
    unsafe fn app_sigfd_read(program: *mut app, out: *mut c_char, size: c_int) -> c_long {
        let Some(process) = Process::of(program).filter(|_| size >= 4) else { return -1 };
        let signal = loop {
            if let Some(signal) = first_for_descriptor(process)
                && pending(process).fetch_and(!signal.bit(), AcqRel) & signal.bit() != 0
            {
                break signal;
            }
            task::block();
            if !process.is_used() {
                return -1;
            }
        };
        crate::text::print_to(out, size, |out| core::fmt::Write::write_fmt(out, format_args!("{}\n", signal.0))).into()
    }
}
