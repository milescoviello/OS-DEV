use core::ffi::c_int;

use super::errors::*;
use super::record::{self, Of};
use super::time::shown_usage;
use super::{Arguments, backtrace, calls};
use crate::descriptors::programs::open_process;
use crate::processes::capabilities::Capability::SignalAnyone;
use crate::processes::threads::{self, NewThread, SHARE_MEMORY};
use crate::processes::usage::Used;
use crate::processes::wait::{NoOutcome, Wanted, Who};
use crate::processes::{Process, end_if_killed, fork, identity, tracees, wait};
use crate::signals::{CONTINUE, Outcome, Signal, groups, send};
use crate::{log, task, user};

const PARENT_WAITS: u64 = 0x4000;
const THREAD: u64 = 0x1_0000;
const SIGNAL_WHEN_IT_ENDS: u64 = 17;

fn start(a: &Arguments, new: NewThread) -> Result<i64, Errno> {
    let process = a.process()?;
    tracees::expect_child(new.flags);
    if new.flags & THREAD != 0 {
        if new.stack == 0 {
            return Err(EINVAL);
        }
        let id = threads::start_linux(process, a.registers, &new).ok_or(EAGAIN)?;
        tracees::show_child(id);
        return Ok(id.into());
    }
    let id = fork::fork_linux(process, a.registers, &new, new.flags & PARENT_WAITS != 0).ok_or(EAGAIN)?;
    if let Some(place) = new.place_for_descriptor() {
        let number = open_process(id as c_int).ok_or(EMFILE)?;
        user::write(place, &number.to_ne_bytes()).then_some(()).ok_or(EFAULT)?;
    }
    Ok(id)
}

fn fork(a: &Arguments, flags: u64) -> Result<i64, Errno> {
    let (stack, id_for_parent, id_for_child, thread_pointer, descriptor_for_parent) = Default::default();
    start(a, NewThread { flags, stack, id_for_parent, id_for_child, thread_pointer, descriptor_for_parent })
}

fn clone(a: &Arguments) -> Result<i64, Errno> {
    let [flags, stack, id_for_parent, id_for_child, thread_pointer] = [0, 1, 2, 3, 4].map(|at| a.word(at));
    let descriptor_for_parent = id_for_parent;
    start(a, NewThread { flags, stack, id_for_parent, id_for_child, thread_pointer, descriptor_for_parent })
}

fn clone_with_structure(a: &Arguments) -> Result<i64, Errno> {
    const SIZE: usize = 64;
    let words = if a.signed(1) < SIZE as i64 { Err(EINVAL) } else { a.read::<[u64; SIZE / 8]>(0).map_err(|_| EINVAL) };
    let [flags, descriptor_for_parent, id_for_child, id_for_parent, _, stack, size, thread_pointer] = words?;
    let stack = if stack == 0 { 0 } else { stack.wrapping_add(size) };
    start(a, NewThread { flags, stack, id_for_parent, id_for_child, thread_pointer, descriptor_for_parent })
}

fn known(id: c_int) -> Result<c_int, Errno> {
    Some(id).filter(|&id| id >= 0).ok_or(ESRCH)
}

fn wait_for_child(a: &Arguments) -> Result<c_int, Errno> {
    const RETURNS: u64 = 1;
    const STOPS: u64 = 2;
    const GOING_ON: u64 = 8;
    let process = a.process()?;
    if a.has(1) {
        a.can_write::<c_int>(1)?;
    }
    let who = match a.int(0) {
        -1 => Who::Any,
        0 => Who::Group(process.group()),
        id if id > 0 => Who::One(id),
        group => Who::Group(group.wrapping_neg()),
    };
    let wanted = Wanted {
        who,
        can_wait: !a.flag(2, RETURNS),
        sees_stops: a.flag(2, STOPS),
        sees_going_on: a.flag(2, GOING_ON),
        sees_traps: true,
        ..Wanted::END_OF_ANY
    };
    let Some(found) = wait::wait(process, &wanted)? else { return Ok(0) };
    a.write_if_wanted(1, found.event.status())?;
    a.write_if_wanted(3, shown_usage(&found.used))?;
    Ok(found.id)
}

impl From<NoOutcome> for Errno {
    fn from(reason: NoOutcome) -> Self {
        match reason {
            NoOutcome::NoChild => ECHILD,
            NoOutcome::Interrupted => EINTR,
        }
    }
}

fn wait_for_details(a: &Arguments) -> Result<(), Errno> {
    const EVENTS: c_int = 0xE;
    type Details = [c_int; 32];
    if a.int(3) & EVENTS == 0 {
        return Err(EINVAL);
    }
    if a.has(2) {
        a.can_write::<Details>(2)?;
    }
    let ended = wait::wait_for_kind(a.process()?, a.int(0), a.int(1), a.int(3))?;
    let mut details: Details = [0; 32];
    if let Some(ended) = &ended {
        let found = wait::details(Some(ended));
        (details[0], details[2]) = (found.si_signo, found.si_code);
        (details[4], details[6]) = (found.si_pid, found.si_status);
    }
    a.write_if_wanted(2, details)?;
    a.write_if_wanted(4, shown_usage(&ended.map_or(Used::default(), |ended| ended.used)))
}

fn end_thread(a: &Arguments) -> Result<(), Errno> {
    let process = a.process()?;
    if process.main_task() == task::current() {
        let code = threads::end_first(process, a.int(0));
        end_if_killed();
        return end(process, code);
    }
    let status = (a.int(0) & 0xFF) << 8;
    tracees::show_end(status);
    tracees::thread_ends(status);
    threads::exit_with(a.int(0))
}

fn end(process: Process, code: c_int) -> Result<(), Errno> {
    if process.is_started_by_kernel() {
        log!("[linux] guest exited with status {code}");
        if code != 0 {
            record::print_recent("a non-zero exit", Of::Everyone, 20);
        }
    }
    tracees::show_end((code & 0xFF) << 8);
    process.exit(code)
}

fn end_by_own_signal(a: &Arguments, process: Process, signal: c_int) -> ! {
    log!("[linux] pid {} ended by its own signal {signal}", process.id());
    record::note_fatal_signal(process.id(), signal);
    record::print_recent("the fatal signal", Of::Everyone, 0);
    backtrace::print(a.registers);
    process.end_by_signal(signal)
}

fn send_signal(a: &Arguments, signal: c_int, raise: impl FnOnce(Signal) -> Option<Outcome>) -> Result<(), Errno> {
    match raise(Signal::new(signal).ok_or(EINVAL)?).ok_or(ESRCH)? {
        Outcome::EndsTheCaller => end_by_own_signal(a, a.process()?, signal),
        _ => Ok(()),
    }
}

fn check_signal(a: &Arguments, to: Process, signal: Option<Signal>) -> Result<(), Errno> {
    let own = a.process()?;
    let goes_on = signal == Some(CONTINUE) && own.session() == to.session();
    if goes_on || identity::of(own).may_signal(&identity::of(to)) { Ok(()) } else { Err(EPERM) }
}

fn send_to_some(a: &Arguments, id: c_int, signal: c_int) -> Result<(), Errno> {
    let (own, signal) = (a.process()?, Signal::new(signal));
    let group = if id == 0 { own.group() } else { id.wrapping_neg() };
    let mut result = Err(ESRCH);
    for to in Process::alive().filter(|to| if id == -1 { *to != own } else { to.group() == group }) {
        match check_signal(a, to, signal) {
            Ok(()) => {
                result = Ok(());
                if let Some(signal) = signal {
                    send_signal(a, signal.number(), |signal| Some(send::raise(to, signal)))?;
                }
            }
            Err(error) => result = result.or(Err(error)),
        }
    }
    result
}

fn send_to(a: &Arguments, id: c_int, signal: c_int) -> Result<(), Errno> {
    if signal != 0 {
        Signal::new(signal).ok_or(EINVAL)?;
    }
    if id <= 0 && !identity::can(a.process()?, SignalAnyone) {
        return send_to_some(a, id, signal);
    }
    if id > 0 {
        check_signal(a, Process::find(id).ok_or(ESRCH)?, Signal::new(signal))?;
    }
    if signal == 0 {
        return send::is_anyone(id).then_some(()).ok_or(ESRCH);
    }
    send_signal(a, signal, |signal| send::raise_for(id, signal))
}

fn send_to_thread(a: &Arguments, process: c_int, thread: c_int, signal: c_int) -> Result<(), Errno> {
    check_signal(a, Process::find_or_current(process.max(0)).ok_or(ESRCH)?, Signal::new(signal))?;
    if signal == 0 {
        return send::is_thread(process, thread).then_some(()).ok_or(ESRCH);
    }
    let main = if process > 0 { process } else { a.process()?.id() };
    let raise_for_main = |signal| if thread == main { send::raise_for(main, signal) } else { None };
    send_signal(a, signal, |signal| send::raise_for_thread(process, thread, signal).or_else(|| raise_for_main(signal)))
}

fn compare(a: &Arguments) -> Result<c_int, Errno> {
    use crate::descriptors::programs::{is_same_opening, sort};
    const FILES: c_int = 0;
    const OTHER_RESOURCES: core::ops::RangeInclusive<c_int> = 1..=6;
    let own = a.process()?.id();
    if a.int(0) != own || a.int(1) != own {
        return Err(EPERM);
    }
    let (first, second) = (a.int(3), a.int(4));
    match a.int(2) {
        FILES => {
            sort(first).and(sort(second)).ok_or(EBADF)?;
            Ok(if first == second || is_same_opening(first, second) {
                0
            } else if first < second {
                1
            } else {
                2
            })
        }
        kind if OTHER_RESOURCES.contains(&kind) => Ok(0),
        _ => Err(EINVAL),
    }
}

fn start_session(a: &Arguments) -> Result<i32, Errno> {
    let process = a.process()?;
    if process.group() == process.id() { Err(EPERM) } else { Ok(groups::setsid()) }
}

calls! {
    getpid 39 |a| => a.process()?.id();
    clone 56 |a| => clone(a)?;
    fork 57 |a| => fork(a, SIGNAL_WHEN_IT_ENDS)?;
    vfork 58 |a| => fork(a, SIGNAL_WHEN_IT_ENDS | PARENT_WAITS | SHARE_MEMORY)?;
    exit 60 |a| => end_thread(a)?;
    wait4 61 |a| => wait_for_child(a)?;
    kill 62 |a| => send_to(a, a.int(0), a.int(1))?;
    setpgid 109 |a| => known(groups::setpgid(a.int(0), a.int(1)))?;
    getppid 110 |a| => a.process()?.living_parent();
    getpgrp 111 |a| => a.process()?.group();
    setsid 112 |a| => start_session(a)?;
    getpgid 121 |a| => known(groups::getpgid(a.int(0)))?;
    getsid 124 |a| => known(groups::getsid(a.int(0)))?;
    gettid 186 |_a| => task::id();
    tkill 200 |a| => {
        let process = Process::with_thread(a.int(0)).ok_or(ESRCH)?;
        send_to_thread(a, process.id(), a.int(0), a.int(1))?;
    };
    set_tid_address 218 |a| => threads::set_tid_address(a.word(0));
    exit_group 231 |a| => end(a.process()?, a.int(0))?;
    tgkill 234 |a| => send_to_thread(a, a.int(0), a.int(1), a.int(2))?;
    waitid 247 |a| => wait_for_details(a)?;
    kcmp 312 |a| => compare(a)?;
    clone3 435 |a| => clone_with_structure(a)?;
}
