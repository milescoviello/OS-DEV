mod awaited;
mod deliver;
mod frame;
pub mod groups;
mod linux;
pub mod send;
pub mod settings;
#[cfg(test)]
mod tests;
pub mod timers;

use core::ffi::c_int;
use core::sync::atomic::{AtomicU64, Ordering::*};

use crate::lock::Lock;
use crate::processes::{MOST as MOST_PROCESSES, Process};
use crate::task::Task;
pub use awaited::{Ended, wait_for_any};
pub use deliver::{
    deliver_after_call, deliver_for_call, deliver_for_fault, deliver_pending, deliver_then_mask, give,
    is_any_deliverable, leave_handler, no_handler_yet, show_fault, wait_for_one, wait_with_mask,
};
pub use groups::{foreground, send_to_group};
pub use send::{
    Outcome, first_for_descriptor, forget, has_for_descriptor, hear, mark_for, raise_own, read_for_descriptor,
    refuse_behind, send, send_or_end, send_to_own_thread, take_for_descriptor, times_changed, want_by_descriptor,
};
pub use settings::{fork, go_on_to_next_program, has_action, ignores_stops, start, start_task};

const COUNT: usize = 65;
const IGNORE: u64 = 1;
const MOST_QUEUED: usize = 32;

pub const KILL: Signal = Signal(9);
pub const CONTINUE: Signal = Signal(18);
pub const STOP: Signal = Signal(19);
pub const STOP_FROM_TERMINAL: Signal = Signal(20);
pub const READS_BEHIND: Signal = Signal(21);
pub const WRITES_BEHIND: Signal = Signal(22);
pub const HANG_UP: Signal = Signal(1);
pub const INTERRUPT: Signal = Signal(2);
pub const QUIT: Signal = Signal(3);
pub const CHILD: Signal = Signal(17);
pub const BROKEN_PIPE: Signal = Signal(13);
pub const FILE_TOO_LARGE: Signal = Signal(25);
pub const SIZE_CHANGED: Signal = Signal(28);
pub const CHANGE: Signal = Signal(29);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signal(u8);

/// Signal 64 has the bit that no other signal uses.
type Set = u64;

const NEVER_BLOCKED: Set = KILL.bit() | STOP.bit();

#[derive(Clone, Copy)]
pub struct Action {
    pub handler: u64,
    pub flags: u32,
    pub blocks: Set,
}

const DEFAULT: Action = Action { handler: 0, flags: 0, blocks: 0 };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sent {
    pub signal: Signal,
    pub code: i32,
    pub value: u64,
    /// The number of a process and its user, or of a timer and how often it was too late.
    pub who: u64,
}

struct Queue {
    sent: [Sent; MOST_QUEUED],
    len: usize,
}

struct Signals {
    actions: [Action; COUNT],
    restorer: u64,
    queue: Queue,
    for_descriptor: Set,
    fault: Option<(u64, i32)>,
    timers: timers::Timers,
}

static SIGNALS: [Lock<Signals>; MOST_PROCESSES] = [const { Lock::new(Signals::NONE) }; MOST_PROCESSES];
/// Apart from the rest, because every return to a program looks at it.
static PENDING: [AtomicU64; MOST_PROCESSES] = [const { AtomicU64::new(0) }; MOST_PROCESSES];

impl Signal {
    pub fn new(number: c_int) -> Option<Self> {
        u8::try_from(number).ok().filter(|&number| (1..COUNT).contains(&usize::from(number))).map(Self)
    }

    fn all() -> impl Iterator<Item = Self> {
        (1..COUNT as u8).map(Self)
    }

    const fn bit(self) -> Set {
        1u64.wrapping_shl(self.0 as u32)
    }

    fn is_in(self, set: Set) -> bool {
        set & self.bit() != 0
    }

    pub fn number(self) -> c_int {
        self.0.into()
    }

    fn stops_the_process(self) -> bool {
        matches!(self, STOP | STOP_FROM_TERMINAL | READS_BEHIND | WRITES_BEHIND)
    }

    fn ends(self, process: Process) -> bool {
        const URGENT: Signal = Signal(23);
        if process.is_linux() {
            !self.stops_the_process() && !matches!(self, CHILD | CONTINUE | URGENT | SIZE_CHANGED)
        } else {
            matches!(self.0, 1..=9 | 11 | 13..=15 | 24 | 25 | 31)
        }
    }
}

impl Action {
    fn is_ignored(&self) -> bool {
        self.handler == IGNORE
    }

    fn is_handled(&self) -> bool {
        self.handler > IGNORE
    }
}

impl Queue {
    const EMPTY: Self = Self { sent: [Sent { signal: Signal(0), code: 0, value: 0, who: 0 }; MOST_QUEUED], len: 0 };

    fn push(&mut self, sent: Sent) -> bool {
        let has_room = self.len < MOST_QUEUED;
        if has_room {
            self.sent[self.len] = sent;
            self.len += 1;
        }
        has_room
    }

    fn find(&self, signal: Signal) -> Option<usize> {
        self.sent[..self.len].iter().position(|sent| sent.signal == signal)
    }

    fn remove(&mut self, index: usize) {
        self.sent.copy_within(index + 1..self.len, index);
        self.len -= 1;
    }
}

impl Signals {
    const NONE: Self = Self {
        actions: [DEFAULT; COUNT],
        restorer: 0,
        queue: Queue::EMPTY,
        for_descriptor: 0,
        fault: None,
        timers: timers::Timers::NONE,
    };

    fn action(&mut self, signal: Signal) -> &mut Action {
        &mut self.actions[usize::from(signal.0)]
    }

    fn is_wanted(&mut self, signal: Signal) -> bool {
        self.action(signal).handler != 0 || signal.is_in(self.for_descriptor)
    }
}

fn with<T>(process: Process, run: impl FnOnce(&mut Signals) -> T) -> T {
    run(&mut SIGNALS[process.slot()].lock())
}

fn action_of(process: Process, signal: Signal) -> Action {
    with(process, |signals| *signals.action(signal))
}

fn pending(process: Process) -> &'static AtomicU64 {
    &PENDING[process.slot()]
}

/// The running task, whose signal fields only it and whoever sends it a signal change.
fn own_task() -> Option<&'static mut Task> {
    // SAFETY: the running task stays while it runs, and the callers do not keep two references.
    unsafe { crate::task::current().as_mut() }
}

impl Task {
    fn note_sent(&mut self, sent: &Sent) {
        (self.sig_q_code, self.sig_q_value, self.sig_q_who) = (sent.code, sent.value, sent.who);
    }
}

fn pending_of(task: &Task) -> &AtomicU64 {
    // SAFETY: the field is aligned, and from here on it is only used as an atomic.
    unsafe { AtomicU64::from_ptr((&raw const task.sig_pending).cast_mut()) }
}
