use core::ffi::c_int;

use super::errors::*;
use super::{Arguments, calls};
use crate::processes::capabilities::Capability::Prefer;
use crate::processes::{Process, identity};
use crate::task;

const PROCESS: c_int = 0;
const GROUP: c_int = 1;
const USER: c_int = 2;

struct Wanted {
    process: Process,
    thread: Option<c_int>,
}

fn wanted(own: Process, kind: c_int, who: c_int) -> Result<impl Iterator<Item = Wanted>, Errno> {
    let who = match kind {
        PROCESS if who == 0 => task::id(),
        GROUP if who == 0 => own.group(),
        USER if who == 0 => identity::of(own).user.real.cast_signed(),
        PROCESS | GROUP | USER => who,
        _ => return Err(EINVAL),
    };
    let is_wanted = move |process: &Process| match kind {
        PROCESS => process.with_tasks(|tasks| tasks.filter(|task| task.id == who).count() > 0),
        GROUP => process.group() == who,
        _ => identity::of(*process).user.real.cast_signed() == who,
    };
    let thread = (kind == PROCESS).then_some(who);
    Ok(Process::alive().filter(is_wanted).map(move |process| Wanted { process, thread }))
}

/// Linux gives 20 for a nice value of 0, because an answer below zero would be an error.
fn priority(a: &Arguments) -> Result<c_int, Errno> {
    const OF_ZERO: c_int = 20;
    let nice = wanted(a.process()?, a.int(0), a.int(1))?.filter_map(|wanted| wanted.process.nice(wanted.thread)).min();
    Ok(OF_ZERO - nice.ok_or(ESRCH)?)
}

fn set_priority(a: &Arguments) -> Result<(), Errno> {
    let own = a.process()?;
    let (who, nice) = (identity::of(own), a.int(2));
    let mut result = Err(ESRCH);
    for Wanted { process, thread } in wanted(own, a.int(0), a.int(1))? {
        if !who.may_signal(&identity::of(process)) {
            return Err(EPERM);
        }
        if !who.can(Prefer) && process.nice(thread).is_some_and(|before| nice < before) {
            return Err(EACCES);
        }
        process.set_nice(thread, nice);
        result = Ok(());
    }
    result
}

/// A real-time program that never waits would keep a whole CPU, so Linux programs only get the usual kinds.
fn check_thread(id: c_int) -> Result<(), Errno> {
    match id {
        0 => Ok(()),
        ..0 => Err(EINVAL),
        _ => Process::with_thread(id).map(|_| ()).ok_or(ESRCH),
    }
}

fn set_policy(a: &Arguments) -> Result<(), Errno> {
    const FOR_ITSELF: c_int = 0x4000_0000;
    check_thread(a.int(0))?;
    is_policy_possible(a.int(1) & !FOR_ITSELF, a.read(2)?)
}

fn is_policy_possible(policy: c_int, priority: c_int) -> Result<(), Errno> {
    const NORMAL: c_int = 0;
    const FIRST_IN_FIRST_OUT: c_int = 1;
    const ROUND_ROBIN: c_int = 2;
    const BATCH: c_int = 3;
    match policy {
        NORMAL | BATCH if priority == 0 => Ok(()),
        FIRST_IN_FIRST_OUT | ROUND_ROBIN => Err(EPERM),
        _ => Err(EINVAL),
    }
}

fn limits_of(policy: c_int) -> Result<[c_int; 2], Errno> {
    match policy {
        1 | 2 => Ok([1, 99]),
        0 | 3 | 5 => Ok([0, 0]),
        _ => Err(EINVAL),
    }
}

fn change_policy(a: &Arguments) -> Result<(), Errno> {
    const KEEPS_POLICY: u32 = 8;
    let thread = if a.int(0) == 0 { task::id() } else { a.int(0) };
    let process = Process::with_thread(thread).ok_or(ESRCH)?;
    let [_, policy, flags, _, nice, priority]: [c_int; 6] = a.read(1)?;
    if flags.cast_unsigned() & KEEPS_POLICY == 0 {
        is_policy_possible(policy, priority)?;
    }
    let who = identity::of(a.process()?);
    if !who.may_signal(&identity::of(process)) {
        return Err(EPERM);
    }
    if !who.can(Prefer) && process.nice(Some(thread)).is_some_and(|before| nice < before) {
        return Err(EPERM);
    }
    process.set_nice(Some(thread), nice);
    Ok(())
}

fn describe_policy(a: &Arguments) -> Result<(), Errno> {
    const SIZE: usize = 48;
    const NICE: usize = 16;
    let thread = if a.int(0) == 0 { task::id() } else { a.int(0) };
    let process = Process::with_thread(thread).ok_or(ESRCH)?;
    if a.word(2) < SIZE as u64 {
        return Err(EINVAL);
    }
    let mut bytes = [0; SIZE];
    bytes[..4].copy_from_slice(&(SIZE as u32).to_le_bytes());
    bytes[NICE..NICE + 4].copy_from_slice(&process.nice(Some(thread)).unwrap_or(0).to_le_bytes());
    a.write(1, bytes)
}

calls! {
    sched_get_priority_max 146 |a| => limits_of(a.int(0))?[1];
    sched_get_priority_min 147 |a| => limits_of(a.int(0))?[0];
    sched_rr_get_interval 148 |a| => a.write(1, [0, task::turn_ms() * 1_000_000])?;
    sched_setattr 314 |a| => change_policy(a)?;
    sched_getattr 315 |a| => describe_policy(a)?;
    getpriority 140 |a| => priority(a)?;
    setpriority 141 |a| => set_priority(a)?;
    sched_setparam 142 |a| => { check_thread(a.int(0))?; if a.read::<c_int>(1)? != 0 { Err(EINVAL)? } };
    sched_getparam 143 |a| => { check_thread(a.int(0))?; a.write(1, 0i32)? };
    sched_setscheduler 144 |a| => set_policy(a)?;
    sched_getscheduler 145 |a| => check_thread(a.int(0))?;
}
