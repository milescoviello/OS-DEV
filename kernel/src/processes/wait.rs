use core::ffi::c_int;
use core::sync::atomic::Ordering::*;

use super::usage::Used;
use super::{MOST, Process, Stage, end, threads};
use crate::descriptors;
use crate::lock::{Lock, with_interrupts};
use crate::signals::{self, CHILD};
use crate::task::{self, Task};
use crate::timer;
use crate::wait::Waiters;
use abi::siginfo;

/// Also held while a process becomes a zombie and while one is taken off the table, so that only one parent gets it.
static WAITING: Lock<[Waiters; MOST]> = Lock::new([const { Waiters::new() }; MOST]);

pub struct Wanted {
    pub id: Option<c_int>,
    pub can_wait: bool,
    pub stays: bool,
}

pub struct Outcome {
    pub id: c_int,
    pub code: c_int,
    pub signal: c_int,
    pub used: Used,
}

pub struct NoChild;

enum Found {
    Outcome(Outcome),
    Ending,
    Running,
    Nobody,
}

pub fn forget(task: *mut Task) {
    WAITING.lock().iter_mut().for_each(|waiters| waiters.forget(task));
}

fn parent_of(process: Process) -> Option<Process> {
    Process::find(process.parent()).filter(|parent| process.parent() != 0 && !parent.has_ended())
}

pub fn child_changed(process: Process) {
    if let Some(parent) = parent_of(process) {
        WAITING.lock()[parent.slot()].wake();
    }
}

/// Until the child has replaced its program or ended.
pub fn wait_for_release(parent: Process, child: Process) {
    let id = child.id();
    loop {
        {
            let mut waiting = WAITING.lock();
            if child.id() != id || child.has_ended() || !child.0.holds_parent.load(Acquire) {
                return waiting[parent.slot()].leave();
            }
            waiting[parent.slot()].join();
        }
        with_interrupts(task::block);
    }
}

/// A process that has ended is only microseconds from leaving its CPU, far less than the shortest sleep.
fn wait_until_off_its_cpu(is_gone: impl Fn() -> bool) {
    const SHORT_NS: u64 = 100_000;
    const LONG_MS: u64 = 1;
    let start = timer::ns();
    while timer::ns() - start < SHORT_NS {
        if is_gone() {
            return;
        }
        with_interrupts(task::give_way);
        core::hint::spin_loop();
    }
    with_interrupts(|| task::sleep_ms(LONG_MS));
}

pub fn wait_for_threads(process: Process) {
    while !threads::are_others_gone(process) {
        wait_until_off_its_cpu(|| threads::are_others_gone(process));
    }
}

pub fn leave_result(process: Process) {
    let parent = parent_of(process);
    {
        let mut waiting = WAITING.lock();
        process.children().filter(|child| child.is_zombie()).for_each(|child| child.set_stage(Stage::Free));
        process.set_stage(if parent.is_some() { Stage::Zombie } else { Stage::Free });
        if let Some(parent) = parent {
            waiting[parent.slot()].wake();
        }
    }
    if let Some(parent) = parent {
        signals::send(parent, CHILD);
    }
}

fn look(process: Process, wanted: &Wanted) -> Found {
    let mut waiting = WAITING.lock();
    let mut found = Found::Nobody;
    for child in process.children().filter(|child| wanted.id.is_none_or(|id| child.id() == id)) {
        if child.is_zombie() {
            let (code, signal) = (child.0.exit_code.load(Relaxed), child.end_signal());
            let used = child.used().plus(child.used_by_children());
            let result = Outcome { id: child.id(), code, signal, used };
            if !wanted.stays {
                process.0.used_by_children.add(used);
                child.set_stage(Stage::Free);
            }
            return Found::Outcome(result);
        }
        if child.has_ended() {
            found = Found::Ending;
        } else if matches!(found, Found::Nobody) {
            found = Found::Running;
        }
    }
    if wanted.can_wait && matches!(found, Found::Running) {
        waiting[process.slot()].join();
    }
    found
}

/// Another task may clean up the child and need this CPU for it, so the parent must not only look again.
fn is_ending(child: Process) -> bool {
    child.is_at(Stage::Leaving) || child.is_at(Stage::Ended) && !threads::are_others_gone(child)
}

pub fn wait(process: Process, wanted: &Wanted) -> Result<Option<Outcome>, NoChild> {
    loop {
        for child in process.children() {
            end::clean(child);
        }
        if process.is_killed() {
            return Ok(None);
        }
        match look(process, wanted) {
            Found::Outcome(result) => return Ok(Some(result)),
            Found::Nobody => return Err(NoChild),
            _ if !wanted.can_wait => return Ok(None),
            Found::Ending => wait_until_off_its_cpu(|| !process.children().any(is_ending)),
            Found::Running => task::block(),
        }
    }
}

/// The numbers are Linux's.
pub fn wait_for_kind(process: Process, kind: c_int, id: c_int, options: c_int) -> Result<Option<Outcome>, NoChild> {
    const PROCESS: c_int = 1;
    const DESCRIPTOR: c_int = 3;
    const RETURNS: c_int = 1;
    const STAYS: c_int = 0x0100_0000;
    let id = match kind {
        DESCRIPTOR => Some(descriptors::process_of(id).ok_or(NoChild)?),
        PROCESS => Some(id),
        _ => None,
    };
    wait(process, &Wanted { id, can_wait: options & RETURNS == 0, stays: options & STAYS != 0 })
}

pub fn details(result: Option<&Outcome>) -> siginfo {
    const ENDED: c_int = 1;
    const KILLED: c_int = 2;
    let none = siginfo { si_signo: CHILD.number(), si_errno: 0, si_code: 0, si_pid: 0, si_uid: 0, si_status: 0 };
    let Some(&Outcome { id, code, signal, .. }) = result else { return none };
    let (si_code, si_status) = if signal != 0 { (KILLED, signal) } else { (ENDED, code) };
    siginfo { si_code, si_pid: id, si_status, ..none }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processes::tests::{end, start, take_turn};

    #[test]
    fn a_child_that_another_task_cleans_up_is_waited_for() {
        let _turn = take_turn();
        let child = start(901);
        for (stage, is_waited_for) in
            [(Stage::Alive, false), (Stage::Ended, false), (Stage::Leaving, true), (Stage::Zombie, false)]
        {
            child.set_stage(stage);
            assert_eq!(is_ending(child), is_waited_for);
        }
        end(child);
    }
}
