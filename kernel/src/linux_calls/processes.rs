use core::ffi::c_int;

use super::errors::*;
use super::record::{self, Of};
use super::time::shown_usage;
use super::{Arguments, backtrace, calls};
use crate::descriptors::programs::open_process;
use crate::processes::capabilities::Capability::{Administer, SignalAnyone};
use crate::processes::threads::{self, NewThread, SHARE_MEMORY};
use crate::processes::usage::Used;
use crate::processes::wait::{Kind, NoOutcome, Wanted, Who};
use crate::processes::{Process, end_if_killed, fork, identity, tracees, wait};
use crate::signals::{CONTINUE, Outcome, Sent, Signal, groups, send};
use crate::{log, task, user};

const PARENT_WAITS: u64 = 0x4000;
const THREAD: u64 = 0x1_0000;
const SIGNAL_WHEN_IT_ENDS: u64 = 17;
const SIGNALS: u64 = 0xFF;

/// A program that asked for a space of its own must not believe that it has one.
fn check_flags(process: Process, flags: u64) -> Result<(), Errno> {
    const SHARES_HANDLERS: u64 = 0x800;
    const NEW_USERS: u64 = 0x1000_0000;
    const NEW_SPACES: u64 = 0x2_0000 | 0x200_0000 | 0x400_0000 | 0x800_0000 | NEW_USERS | 0x2000_0000 | 0x4000_0000;
    let needs = |flag, other| flags & flag == 0 || flags & other != 0;
    if !needs(SHARES_HANDLERS, SHARE_MEMORY) || !needs(THREAD, SHARES_HANDLERS) {
        return Err(EINVAL);
    }
    match flags & NEW_SPACES {
        0 => Ok(()),
        spaces if spaces != NEW_USERS && !identity::can(process, Administer) => Err(EPERM),
        _ => Err(EINVAL),
    }
}

fn start(a: &Arguments, new: NewThread) -> Result<i64, Errno> {
    let process = a.process()?;
    check_flags(process, new.flags)?;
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
    let signal_at_end = (flags & SIGNALS) as i32;
    start(
        a,
        NewThread { flags, stack, id_for_parent, id_for_child, thread_pointer, descriptor_for_parent, signal_at_end },
    )
}

fn clone(a: &Arguments) -> Result<i64, Errno> {
    let [flags, stack, id_for_parent, id_for_child, thread_pointer] = [0, 1, 2, 3, 4].map(|at| a.word(at));
    let (descriptor_for_parent, signal_at_end) = (id_for_parent, (flags & SIGNALS) as i32);
    start(
        a,
        NewThread { flags, stack, id_for_parent, id_for_child, thread_pointer, descriptor_for_parent, signal_at_end },
    )
}

fn clone_with_structure(a: &Arguments) -> Result<i64, Errno> {
    const LEAST: usize = 64;
    const MOST: usize = 4096;
    let len = a.len(1);
    if len < LEAST {
        return Err(EINVAL);
    }
    if len > MOST {
        return Err(E2BIG);
    }
    // What a newer program sets and this kernel does not know cannot just be left out.
    if a.input(0, len)?[LEAST..].iter().any(|&byte| byte != 0) {
        return Err(if len > LEAST + 3 * size_of::<u64>() { E2BIG } else { EINVAL });
    }
    let words = a.read::<[u64; LEAST / 8]>(0)?;
    let [flags, descriptor_for_parent, id_for_child, id_for_parent, signal, stack, size, thread_pointer] = words;
    if flags & SIGNALS != 0 || signal > 64 || (stack == 0) != (size == 0) {
        return Err(EINVAL);
    }
    let (stack, signal_at_end) = (stack.wrapping_add(size), signal as i32);
    start(
        a,
        NewThread { flags, stack, id_for_parent, id_for_child, thread_pointer, descriptor_for_parent, signal_at_end },
    )
}

fn known(id: c_int) -> Result<c_int, Errno> {
    Some(id).filter(|&id| id >= 0).ok_or(ESRCH)
}

fn wait_for_child(a: &Arguments) -> Result<c_int, Errno> {
    const RETURNS: u64 = 1;
    const STOPS: u64 = 2;
    const GOING_ON: u64 = 8;
    const KINDS: u64 = 0xE000_0000;
    let process = a.process()?;
    if a.word(2) as u32 as u64 & !(RETURNS | STOPS | GOING_ON | KINDS) != 0 {
        return Err(EINVAL);
    }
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
        kind: Kind::of(a.int(2)),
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
    const RETURNS: c_int = 1;
    const BY_DESCRIPTOR: c_int = 3;
    type Details = [c_int; 32];
    if a.int(3) & EVENTS == 0 {
        return Err(EINVAL);
    }
    if a.has(2) {
        a.can_write::<Details>(2)?;
    }
    let does_not_wait = a.int(0) == BY_DESCRIPTOR && !crate::descriptors::programs::waits(a.int(1));
    let options = if does_not_wait { a.int(3) | RETURNS } else { a.int(3) };
    let ended = wait::wait_for_kind(a.process()?, a.int(0), a.int(1), options)?;
    if ended.is_none() && options != a.int(3) {
        return Err(EAGAIN);
    }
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

fn send_signal(a: &Arguments, sent: Sent, raise: impl FnOnce(Sent) -> Option<Outcome>) -> Result<(), Errno> {
    match raise(sent).ok_or(ESRCH)? {
        Outcome::EndsTheCaller => end_by_own_signal(a, a.process()?, sent.signal.number()),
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
                    send_signal(a, Sent::by(own, signal, Sent::BY_PROGRAM), |sent| Some(send::raise(to, sent)))?;
                }
            }
            Err(error) => result = result.or(Err(error)),
        }
    }
    result
}

fn send_to(a: &Arguments, id: c_int, signal: c_int) -> Result<(), Errno> {
    let of_thread = || Process::with_thread(id).filter(|_| id > 0 && Process::find(id).is_none());
    let id = of_thread().map_or(id, Process::id);
    let own = a.process()?;
    if signal != 0 {
        Signal::new(signal).ok_or(EINVAL)?;
    }
    if id <= 0 && !identity::can(own, SignalAnyone) {
        return send_to_some(a, id, signal);
    }
    if id > 0 {
        check_signal(a, Process::find(id).ok_or(ESRCH)?, Signal::new(signal))?;
    }
    let Some(signal) = Signal::new(signal) else { return send::is_anyone(id).then_some(()).ok_or(ESRCH) };
    send_signal(a, Sent::by(own, signal, Sent::BY_PROGRAM), |sent| send::raise_for(id, sent))
}

fn send_to_thread(a: &Arguments, process: c_int, thread: c_int, signal: c_int) -> Result<(), Errno> {
    if signal != 0 {
        Signal::new(signal).ok_or(EINVAL)?;
    }
    check_signal(a, Process::find_or_current(process.max(0)).ok_or(ESRCH)?, Signal::new(signal))?;
    let Some(signal) = Signal::new(signal) else {
        return send::is_thread(process, thread).then_some(()).ok_or(ESRCH);
    };
    let main = if process > 0 { process } else { a.process()?.id() };
    let raise_for_main = |sent| if thread == main { send::raise_for(main, sent) } else { None };
    let sent = Sent::by(a.process()?, signal, Sent::TO_THREAD);
    send_signal(a, sent, |sent| send::raise_for_thread(process, thread, sent).or_else(|| raise_for_main(sent)))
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
