use core::ffi::c_int;
use core::sync::atomic::Ordering::*;

use super::usage::Used;
use super::{MOST, Process, Stage, end, threads, tracees};
use crate::descriptors;
use crate::lock::{Lock, with_interrupts};
use crate::signals::{self, CHILD, CONTINUE, Sent, Signal};
use crate::task::{self, Task};
use crate::timer;
use crate::wait::Waiters;
use abi::siginfo;

/// Also held while a process becomes a zombie and while one is taken off the table, so that only one parent gets it.
static WAITING: Lock<[Waiters; MOST]> = Lock::new([const { Waiters::new() }; MOST]);
/// Those that wait for a process through a file.
static WAITING_FOR_ENDS: Lock<Waiters> = Lock::new(Waiters::new());

#[derive(Clone, Copy)]
pub enum Who {
    Any,
    One(c_int),
    Group(c_int),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Usual,
    Clones,
    All,
}

pub struct Wanted {
    pub who: Who,
    pub kind: Kind,
    pub can_wait: bool,
    pub stays: bool,
    pub sees_ends: bool,
    pub sees_stops: bool,
    pub sees_going_on: bool,
    pub sees_traps: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Ended { code: c_int, signal: c_int },
    Stopped(c_int),
    GoesOn,
    Trapped(c_int),
}

pub struct Outcome {
    pub id: c_int,
    pub event: Event,
    pub used: Used,
}

pub enum NoOutcome {
    NoChild,
    Interrupted,
}

impl Who {
    fn is(self, child: Process) -> bool {
        match self {
            Self::Any => true,
            Self::One(id) => child.id() == id,
            Self::Group(group) => child.group() == group,
        }
    }
}

impl Kind {
    pub fn of(options: c_int) -> Self {
        const ALL: c_int = 0x4000_0000;
        const CLONES: c_int = c_int::MIN;
        match options {
            _ if options & ALL != 0 => Self::All,
            _ if options & CLONES != 0 => Self::Clones,
            _ => Self::Usual,
        }
    }
}

impl Wanted {
    fn is(&self, child: Process) -> bool {
        let is_clone = child.0.signal_at_end.load(Relaxed) != CHILD.number();
        self.who.is(child) && (self.kind == Kind::All || is_clone == (self.kind == Kind::Clones))
    }

    pub const END_OF_ANY: Self = Self {
        who: Who::Any,
        kind: Kind::Usual,
        can_wait: true,
        stays: false,
        sees_ends: true,
        sees_stops: false,
        sees_going_on: false,
        sees_traps: false,
    };
}

impl Event {
    pub fn of_status(status: c_int) -> Self {
        Self::Ended { code: status >> 8 & 0xFF, signal: status & 0x7F }
    }

    pub fn status(self) -> c_int {
        const STOPPED: c_int = 0x7F;
        const GOES_ON: c_int = 0xFFFF;
        match self {
            Self::Ended { code, signal: 0 } => (code & 0xFF) << 8,
            Self::Ended { signal, .. } => signal & 0x7F,
            Self::Stopped(signal) | Self::Trapped(signal) => signal << 8 | STOPPED,
            Self::GoesOn => GOES_ON,
        }
    }
}

enum Found {
    Outcome(Outcome),
    Leaving,
    Ending,
    Running,
    Nobody,
}

pub fn forget(task: *mut Task) {
    WAITING.lock().iter_mut().for_each(|waiters| waiters.forget(task));
    WAITING_FOR_ENDS.lock().forget(task);
}

pub fn hear_of_ends(joins: bool) {
    WAITING_FOR_ENDS.lock().hear(joins);
}

pub fn parent_of(process: Process) -> Option<Process> {
    Process::find(process.parent()).filter(|parent| process.parent() != 0 && !parent.has_ended())
}

pub fn child_changed(process: Process) {
    if let Some(parent) = parent_of(process) {
        WAITING.lock()[parent.slot()].wake();
    }
}

pub fn is_waited_for(process: Process) -> bool {
    parent_of(process).is_some_and(|parent| !WAITING.lock()[parent.slot()].is_empty())
}

pub fn has_news(parent: Process) {
    WAITING.lock()[parent.slot()].wake();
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
pub fn wait_until_off_its_cpu(is_gone: impl Fn() -> bool) {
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

fn event_of_end(process: Process) -> Event {
    Event::Ended { code: process.0.exit_code.load(Relaxed), signal: process.end_signal() }
}

fn heir_of(process: Process) -> Option<Process> {
    core::iter::successors(parent_of(process), |parent| parent_of(*parent)).find(|parent| parent.adopts_orphans())
}

pub fn leave_result(process: Process) {
    tracees::process_ends(process, event_of_end(process).status());
    let parent = parent_of(process);
    // Whoever takes the result knows that the signal has come before it.
    if let Some((parent, signal)) = parent.zip(Signal::new(process.0.signal_at_end.load(Relaxed))) {
        signals::send_or_end(parent, Sent { signal, ..news_of(process, event_of_end(process)) });
    }
    let heir = heir_of(process);
    if let Some(heir) = heir {
        for child in process.children().filter(|child| child.is_zombie()) {
            signals::send_or_end(heir, news_of(child, event_of_end(child)));
        }
    }
    {
        let mut waiting = WAITING.lock();
        for child in process.children() {
            match heir {
                Some(heir) => {
                    child.0.parent.store(heir.id(), Relaxed);
                    waiting[heir.slot()].wake();
                }
                None if child.is_zombie() => child.set_stage(Stage::Free),
                None => {}
            }
        }
        process.set_stage(if parent.is_some() { Stage::Zombie } else { Stage::Free });
        if let Some(parent) = parent {
            waiting[parent.slot()].wake();
        }
    }
    WAITING_FOR_ENDS.lock().wake();
}

fn look(process: Process, wanted: &Wanted) -> Found {
    let mut waiting = WAITING.lock();
    let mut found = match tracees::next_news(process, wanted) {
        Some(Some((id, event))) => return Found::Outcome(Outcome { id, event, used: Used::default() }),
        Some(None) => Found::Running,
        None => Found::Nobody,
    };
    for child in process.children().filter(|&child| wanted.is(child)) {
        if let Some(event) = child.take_news(wanted).filter(|_| !child.has_ended()) {
            return Found::Outcome(Outcome { id: child.id(), event, used: child.used() });
        }
        if child.is_zombie() && wanted.sees_ends {
            let used = child.used().plus(child.used_by_children());
            let result = Outcome { id: child.id(), event: event_of_end(child), used };
            if !wanted.stays {
                process.0.used_by_children.add(used);
                child.set_stage(Stage::Free);
            }
            return Found::Outcome(result);
        }
        // `leave_result` needs the lock to go on from here, so the result cannot come between this look and the answer.
        if child.is_at(Stage::Leaving) && wanted.sees_ends || matches!(found, Found::Leaving) {
            found = Found::Leaving;
        } else if child.has_ended() && wanted.sees_ends {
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
    child.is_at(Stage::Leaving) || child.is_at(Stage::Ended) && !threads::are_gone(child)
}

pub fn wait(process: Process, wanted: &Wanted) -> Result<Option<Outcome>, NoOutcome> {
    // The signal of these has come already, and it says that there is a result.
    let is_leaving = || process.children().any(|child| wanted.is(child) && child.is_at(Stage::Leaving));
    loop {
        for child in process.children() {
            end::clean(child);
        }
        if process.is_killed() {
            return Ok(None);
        }
        match look(process, wanted) {
            Found::Outcome(result) => return Ok(Some(result)),
            Found::Nobody => return Err(NoOutcome::NoChild),
            Found::Leaving => wait_until_off_its_cpu(|| !is_leaving()),
            _ if !wanted.can_wait => return Ok(None),
            _ if process.is_linux() && signals::is_any_deliverable() => return Err(NoOutcome::Interrupted),
            Found::Ending => wait_until_off_its_cpu(|| !process.children().any(is_ending)),
            Found::Running => task::block(),
        }
    }
}

/// The numbers are Linux's.
pub fn wait_for_kind(process: Process, kind: c_int, id: c_int, options: c_int) -> Result<Option<Outcome>, NoOutcome> {
    const PROCESS: c_int = 1;
    const GROUP: c_int = 2;
    const DESCRIPTOR: c_int = 3;
    const RETURNS: c_int = 1;
    const STOPS: c_int = 2;
    const ENDS: c_int = 4;
    const GOING_ON: c_int = 8;
    const STAYS: c_int = 0x0100_0000;
    let who = match kind {
        DESCRIPTOR => Who::One(descriptors::process_of(id).ok_or(NoOutcome::NoChild)?),
        PROCESS => Who::One(id),
        GROUP => Who::Group(if id == 0 { process.group() } else { id }),
        _ => Who::Any,
    };
    let sees = |option| options & option != 0;
    let wanted = Wanted {
        who,
        kind: Kind::of(options),
        can_wait: !sees(RETURNS),
        stays: sees(STAYS),
        sees_ends: sees(ENDS),
        sees_stops: sees(STOPS),
        sees_going_on: sees(GOING_ON),
        sees_traps: true,
    };
    wait(process, &wanted)
}

pub fn news_of(child: Process, event: Event) -> Sent {
    let found = details(Some(&Outcome { id: child.id(), event, used: Used::default() }));
    Sent { value: u64::from(found.si_status.cast_unsigned()), ..Sent::by(child, CHILD, found.si_code) }
}

pub fn details(result: Option<&Outcome>) -> siginfo {
    const ENDED: c_int = 1;
    const KILLED: c_int = 2;
    const TRAPPED: c_int = 4;
    const STOPPED: c_int = 5;
    const GOES_ON: c_int = 6;
    let none = siginfo { si_signo: CHILD.number(), si_errno: 0, si_code: 0, si_pid: 0, si_uid: 0, si_status: 0 };
    let Some(&Outcome { id, event, .. }) = result else { return none };
    let (si_code, si_status) = match event {
        Event::Ended { code, signal: 0 } => (ENDED, code),
        Event::Ended { signal, .. } => (KILLED, signal),
        Event::Stopped(signal) => (STOPPED, signal),
        Event::Trapped(status) => (TRAPPED, status),
        Event::GoesOn => (GOES_ON, CONTINUE.number()),
    };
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
