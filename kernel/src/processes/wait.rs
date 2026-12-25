use core::ffi::c_int;
use core::sync::atomic::Ordering::*;

use super::{MOST, Process, Stage, end};
use crate::descriptors;
use crate::lock::{Lock, with_interrupts};
use crate::signals::{self, CHILD};
use crate::task::{self, Task};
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
            let result = Outcome { id: child.id(), code, signal };
            if !wanted.stays {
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

pub fn wait(process: Process, wanted: &Wanted) -> Result<Option<Outcome>, NoChild> {
    const UNTIL_OFF_ITS_CPU_MS: u64 = 1;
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
            Found::Ending => with_interrupts(|| task::sleep_ms(UNTIL_OFF_ITS_CPU_MS)),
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
    let Some(&Outcome { id, code, signal }) = result else { return none };
    let (si_code, si_status) = if signal != 0 { (KILLED, signal) } else { (ENDED, code) };
    siginfo { si_code, si_pid: id, si_status, ..none }
}
