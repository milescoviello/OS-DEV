use core::ffi::{c_int, c_long};
use core::sync::atomic::Ordering::*;

use capi::export;

use super::{MOST, Process, Stage, end};
use crate::bindings::siginfo;
use crate::descriptors;
use crate::lock::{Lock, with_interrupts};
use crate::signals::{self, CHILD};
use crate::task::{self, Task};
use crate::wait::Waiters;

/// Also held while a process becomes a zombie and while one is taken off the table, so that only one parent gets it.
static WAITING: Lock<[Waiters; MOST]> = Lock::new([const { Waiters::new() }; MOST]);

struct Wanted {
    id: Option<c_int>,
    can_wait: bool,
    stays: bool,
}

struct Outcome {
    id: c_int,
    code: c_int,
    signal: c_int,
}

struct NoChild;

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

fn wait(process: Process, wanted: &Wanted) -> Result<Option<Outcome>, NoChild> {
    const UNTIL_OFF_ITS_CPU_MS: u64 = 1;
    loop {
        for child in process.children() {
            end::clean(child);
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

unsafe fn wait_for_c(id: c_int, status: *mut c_int, signal: *mut c_int, can_wait: bool) -> c_long {
    let wanted = Wanted { id: (id > 0).then_some(id), can_wait, stays: false };
    match Process::current().ok_or(NoChild).and_then(|process| wait(process, &wanted)) {
        Err(NoChild) => -1,
        Ok(None) => 0,
        Ok(Some(result)) => {
            for (out, value) in [(status, result.code), (signal, result.signal)] {
                if !out.is_null() {
                    // SAFETY: the caller passes null or room for a number.
                    unsafe { out.write(value) };
                }
            }
            result.id.into()
        }
    }
}

export! {
    unsafe fn app_waitpid(id: c_int, status: *mut c_int) -> c_long {
        wait_for_c(id, status, core::ptr::null_mut(), true)
    }
    unsafe fn app_wait4_sig(id: c_int, status: *mut c_int, signal: *mut c_int, returns: c_int) -> c_long {
        wait_for_c(id, status, signal, returns == 0)
    }
    unsafe fn app_waitid(kind: c_int, id: c_int, out: *mut siginfo, options: c_int) -> c_long {
        const PROCESS: c_int = 1;
        const DESCRIPTOR: c_int = 3;
        const RETURNS: c_int = 1;
        const STAYS: c_int = 0x0100_0000;
        const ENDED: c_int = 1;
        const KILLED: c_int = 2;
        let id = match kind {
            DESCRIPTOR => match descriptors::process_of(id) {
                None => return -1,
                id => id,
            },
            PROCESS => Some(id),
            _ => None,
        };
        let wanted = Wanted { id, can_wait: options & RETURNS == 0, stays: options & STAYS != 0 };
        let Ok(result) = Process::current().ok_or(NoChild).and_then(|process| wait(process, &wanted)) else {
            return -1;
        };
        if let Some(out) = out.as_mut() {
            *out = siginfo { si_signo: CHILD.number(), si_errno: 0, si_code: 0, si_pid: 0, si_uid: 0, si_status: 0 };
            if let Some(result) = result {
                let is_killed = result.signal != 0;
                out.si_code = if is_killed { KILLED } else { ENDED };
                out.si_pid = result.id;
                out.si_status = if is_killed { result.signal } else { result.code };
            }
        }
        0
    }
}
