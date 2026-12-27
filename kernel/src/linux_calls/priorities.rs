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
fn set_policy(a: &Arguments) -> Result<(), Errno> {
    const FOR_ITSELF: c_int = 0x4000_0000;
    const NORMAL: c_int = 0;
    const FIRST_IN_FIRST_OUT: c_int = 1;
    const ROUND_ROBIN: c_int = 2;
    const BATCH: c_int = 3;
    match a.int(1) & !FOR_ITSELF {
        NORMAL | BATCH if a.read::<c_int>(2)? == 0 => Ok(()),
        FIRST_IN_FIRST_OUT | ROUND_ROBIN => Err(EPERM),
        _ => Err(EINVAL),
    }
}

calls! {
    getpriority 140 |a| => priority(a)?;
    setpriority 141 |a| => set_priority(a)?;
    sched_setparam 142 |a| => if a.read::<c_int>(1)? != 0 { Err(EINVAL)? };
    sched_getparam 143 |a| => a.write_if_wanted(1, 0i32)?;
    sched_setscheduler 144 |a| => set_policy(a)?;
    sched_getscheduler 145 |_a| => ();
}
