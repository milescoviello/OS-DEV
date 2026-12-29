use core::ffi::{c_int, c_long};
use core::fmt::Write;

use super::*;
use crate::descriptors::Refusal;
use crate::lock::Lock;
use crate::processes::{Process, trace};
use crate::task::DEAD;
use crate::text::Text;
use crate::wait::Waiters;
use crate::{log, task};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    EndsTheCaller,
    Kills,
}

/// The tracer sees every signal, also one that the program ignores, and decides what becomes of it.
fn leave_to_tracer(process: Process, signal: Signal) -> bool {
    if signal == KILL || !process.is_traced() {
        return false;
    }
    pending(process).fetch_or(signal.bit(), AcqRel);
    wake_threads(process, signal);
    true
}

/// Those that read signals from a file, which blocked signals do not wake.
static READERS: Lock<Waiters> = Lock::new(Waiters::new());

pub fn forget(task: *mut Task) {
    READERS.lock().forget(task);
}

pub fn hear(joins: bool) {
    READERS.lock().hear(joins);
}

pub fn times_changed() -> u32 {
    READERS.lock().times_woken()
}

fn wake_threads(process: Process, signal: Signal) {
    READERS.lock().wake();
    process.with_tasks(|tasks| {
        for thread in tasks.filter(|task| !signal.is_in(task.sig_blocked) || signal.is_in(task.sig_awaited)) {
            // SAFETY: the task stays, and waking one that has ended does nothing.
            unsafe { task::wake(core::ptr::from_ref(thread).cast_mut()) };
            task::interrupt(thread);
        }
    });
}

fn is_held_back(process: Process, signal: Signal) -> bool {
    let is_blocked = |tasks: &mut dyn Iterator<Item = &Task>| {
        let mut tasks = tasks.filter(|task| task.state != DEAD).peekable();
        tasks.peek().is_some() && tasks.all(|task| signal.is_in(task.sig_blocked))
    };
    process.is_linux() && !signal.is_in(NEVER_BLOCKED) && process.with_tasks(is_blocked)
}

fn hold_back(process: Process, signal: Signal) {
    pending(process).fetch_or(signal.bit(), AcqRel);
    wake_threads(process, signal);
}

/// The caller keeps the task from being freed.
pub fn mark_for(task: &Task, signal: Signal) {
    pending_of(task).fetch_or(signal.bit(), AcqRel);
    READERS.lock().wake();
    // SAFETY: the task stays, as the caller promises.
    unsafe { task::wake(core::ptr::from_ref(task).cast_mut()) };
}

pub fn send_to_own_thread(signal: Signal) {
    if let Some(task) = own_task() {
        pending_of(task).fetch_or(signal.bit(), AcqRel);
    }
}

fn stop_or_continue(process: Process, signal: Signal, note: &str) -> bool {
    if leave_to_tracer(process, signal) {
        return true;
    }
    if signal == CONTINUE {
        process.go_on();
        return !with(process, |signals| signals.is_wanted(signal));
    }
    let stops = signal.stops_the_process()
        && (signal == STOP
            || action_of(process, signal).handler == 0
                && !is_held_back(process, signal)
                && !(process.is_linux() && groups::has_no_shell(process.group())));
    if stops && !process.has_ended() {
        log!("[app] pid {} STOPPED by signal {}{note}", process.id(), signal.number());
        process.stop(signal.number());
    }
    stops
}

pub fn refuse_behind(process: Process, signal: Signal) -> Option<Refusal> {
    let is_blocked = own_task().is_some_and(|task| signal.is_in(task.sig_blocked));
    if is_blocked || action_of(process, signal).is_ignored() || groups::has_no_shell(process.group()) {
        return (signal == READS_BEHIND).then_some(Refusal::HungUp);
    }
    groups::send_to_group(process.group(), signal);
    Some(Refusal::StopsFirst)
}

pub fn send(process: Process, signal: Signal) {
    if stop_or_continue(process, signal, "")
        || !with(process, |signals| signals.is_wanted(signal)) && !is_held_back(process, signal)
    {
        return;
    }
    pending(process).fetch_or(signal.bit(), AcqRel);
    process.wake();
    wake_threads(process, signal);
}

/// A signal that the process neither handles nor ignores does what it does by default.
pub fn send_or_end(process: Process, signal: Signal) {
    if leave_to_tracer(process, signal) {
        return;
    }
    let is_wanted = || with(process, |signals| signals.is_wanted(signal));
    if signal.ends(process) && !is_wanted() && !is_held_back(process, signal) {
        process.kill_by(signal.number());
    } else {
        send(process, signal);
    }
}

pub fn send_with_value(process: Process, sent: Sent) -> Option<()> {
    if process.is_traced() {
        with(process, |signals| signals.queue.push(sent)).then_some(())?;
    }
    if stop_or_continue(process, sent.signal, " (queued)") {
        return Some(());
    }
    let is_held_back = is_held_back(process, sent.signal);
    if sent.signal.ends(process) && !is_held_back && !with(process, |signals| signals.is_wanted(sent.signal)) {
        process.kill_by(sent.signal.number());
        return Some(());
    }
    let is_taken = with(process, |signals| match signals.action(sent.signal).handler {
        0 if !is_held_back => sent.signal.is_in(signals.for_descriptor),
        _ => signals.queue.push(sent),
    });
    if !is_taken {
        return None;
    }
    pending(process).fetch_or(sent.signal.bit(), AcqRel);
    process.wake();
    wake_threads(process, sent.signal);
    Some(())
}

pub fn send_to_thread_with_value(process: Process, thread: c_int, sent: Sent) -> Option<()> {
    with(process, |signals| signals.queue.push(sent)).then_some(())?;
    raise_for_task(process, thread, sent.signal).map(|_| ())
}

fn act_by_default(process: Process, signal: Signal, is_own: bool) -> Outcome {
    if !signal.ends(process) {
        Outcome::Done
    } else if is_own {
        Outcome::EndsTheCaller
    } else {
        process.kill_by(signal.number());
        Outcome::Kills
    }
}

pub fn raise(process: Process, signal: Signal) -> Outcome {
    if stop_or_continue(process, signal, "") {
        return Outcome::Done;
    }
    let action = action_of(process, signal);
    if action.is_handled() {
        send(process, signal);
    }
    if action.handler != 0 {
        return Outcome::Done;
    }
    if is_held_back(process, signal) {
        hold_back(process, signal);
        return Outcome::Done;
    }
    act_by_default(process, signal, Some(process) == Process::current())
}

fn in_group(group: c_int) -> impl Iterator<Item = Process> {
    Process::alive().filter(move |process| !process.is_zombie() && process.group() == group)
}

fn others() -> impl Iterator<Item = Process> {
    const FIRST_PROCESS: c_int = 1;
    let own = Process::current();
    Process::alive()
        .filter(move |&process| !process.is_zombie() && Some(process) != own && process.id() != FIRST_PROCESS)
}

fn raise_in_group(group: c_int, signal: Signal) -> Option<Outcome> {
    let own = Process::current();
    let mut has_any = false;
    for process in in_group(group) {
        has_any = true;
        if Some(process) != own {
            raise(process, signal);
        }
    }
    let of_own = own.filter(|own| !own.has_ended() && own.group() == group).map(|own| raise(own, signal));
    has_any.then(|| if of_own == Some(Outcome::EndsTheCaller) { Outcome::EndsTheCaller } else { Outcome::Done })
}

fn raise_everywhere(signal: Signal) -> Option<Outcome> {
    others().fold(None, |_, process| {
        raise(process, signal);
        Some(Outcome::Done)
    })
}

fn raise_for_task(process: Process, id: c_int, signal: Signal) -> Option<Outcome> {
    if process.is_traced() && signal != KILL {
        let mark = |found: &Task| pending_of(found).fetch_or(signal.bit(), AcqRel);
        process.with_tasks(|tasks| tasks.filter(|task| task.id == id).map(mark).last())?;
        wake_threads(process, signal);
        return Some(Outcome::Done);
    }
    if signal.stops_the_process() || signal == CONTINUE {
        (process.with_tasks(|tasks| tasks.filter(|task| task.id == id).count()) > 0).then_some(())?;
        return Some(raise(process, signal));
    }
    let action = action_of(process, signal);
    let (is_own, waits) = process.with_tasks(|tasks| {
        let mut matching = tasks.filter(|task| task.id == id && task.state != DEAD);
        let found = matching.next()?;
        let task = core::ptr::from_ref(found).cast_mut();
        let waits = process.is_linux() && signal != KILL && signal.is_in(found.sig_blocked);
        if action.is_handled() || waits {
            pending_of(found).fetch_or(signal.bit(), AcqRel);
            READERS.lock().wake();
            // SAFETY: the task stays.
            unsafe { task::wake(task) };
            task::interrupt(task);
        }
        Some((task == task::current(), waits))
    })?;
    if action.handler != 0 || waits { Some(Outcome::Done) } else { Some(act_by_default(process, signal, is_own)) }
}

pub fn raise_own(process: Process, number: c_int) {
    if !trace::shows_signal(process, number)
        && let Some(signal) = Signal::new(number)
    {
        send(process, signal);
    }
}

pub fn first_for_descriptor(process: Process) -> Option<Signal> {
    let waiting = pending(process).load(Acquire);
    with(process, |signals| {
        let wanted = waiting & signals.for_descriptor;
        Signal::all().find(|&signal| signal.is_in(wanted) && signals.action(signal).handler == 0)
    })
}

pub fn want_by_descriptor(process: Process, wanted: Set) {
    with(process, |signals| signals.for_descriptor |= wanted);
}

pub fn has_for_descriptor(process: Process, wanted: Set) -> bool {
    let of_thread = own_task().map_or(0, |task| pending_of(task).load(Acquire));
    (pending(process).load(Acquire) | of_thread) & wanted != 0
}

pub fn take_for_descriptor(process: Process, wanted: Set) -> Option<Sent> {
    awaited::take_any(process, own_task()?, wanted)
}

pub fn read_for_descriptor(process: Process, out: &mut [u8]) -> Option<usize> {
    const SMALLEST: usize = 4;
    (out.len() >= SMALLEST).then_some(())?;
    let signal = loop {
        if let Some(signal) = first_for_descriptor(process)
            && pending(process).fetch_and(!signal.bit(), AcqRel) & signal.bit() != 0
        {
            break signal;
        }
        task::block();
        if !process.is_used() {
            return None;
        }
    };
    let last = out.len() - 1;
    let mut text = Text::new(&mut out[..last]);
    _ = writeln!(text, "{}", signal.0);
    let len = text.len();
    out[len] = 0;
    Some(len)
}

pub fn sigqueue(id: c_int, number: c_int, value: u64) -> c_int {
    const SENT_WITH_VALUE: i32 = -1;
    let (Some(process), Some(signal)) = (Process::find_or_current(id), Signal::new(number)) else { return -1 };
    let sent = Sent { signal, code: SENT_WITH_VALUE, value, who: 0 };
    if send_with_value(process, sent).is_some() { 0 } else { -1 }
}

pub fn signalfd(wanted: u32) -> c_long {
    let Some(process) = Process::current() else { return -1 };
    with(process, |signals| signals.for_descriptor |= Set::from(wanted));
    0
}

pub fn raise_for(id: c_int, signal: Signal) -> Option<Outcome> {
    match id {
        1.. => Process::find(id).map(|process| raise(process, signal)),
        0 => raise_in_group(Process::current().map_or(0, Process::group), signal),
        -1 => raise_everywhere(signal),
        _ => raise_in_group(id.wrapping_neg(), signal),
    }
}

pub fn is_anyone(id: c_int) -> bool {
    match id {
        1.. => Process::find(id).is_some(),
        0 => true,
        -1 => others().next().is_some(),
        _ => in_group(id.wrapping_neg()).next().is_some(),
    }
}

pub fn is_thread(process: c_int, thread: c_int) -> bool {
    let is_it = |process: Process| {
        process.with_tasks(|tasks| tasks.filter(|task| task.id == thread && task.state != DEAD).count() > 0)
            || process.id() == thread
    };
    Process::find_or_current(process.max(0)).is_some_and(is_it)
}

pub fn raise_for_thread(process: c_int, thread: c_int, signal: Signal) -> Option<Outcome> {
    raise_for_task(Process::find_or_current(process.max(0))?, thread, signal)
}
