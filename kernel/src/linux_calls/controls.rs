use core::ffi::c_int;

use super::errors::*;
use super::{Arguments, calls, filters};
use crate::processes::capabilities::COUNT;
use crate::processes::identity;
use crate::processes::names::{names, own_name, rename_own_thread};
use crate::signals::Signal;
use crate::task;

fn control(a: &Arguments) -> Result<c_int, Errno> {
    const SET_SIGNAL_WHEN_PARENT_ENDS: c_int = 1;
    const SIGNAL_WHEN_PARENT_ENDS: c_int = 2;
    const CAN_BE_TRACED: c_int = 3;
    const SET_CAN_BE_TRACED: c_int = 4;
    const KEEPS_CAPABILITIES: c_int = 7;
    const KEEP_CAPABILITIES: c_int = 8;
    const MODE_OF_FILTERS: c_int = 21;
    const SET_FILTERS: c_int = 22;
    const PASS_CALLS_BACK: c_int = 59;
    const HAS_CAPABILITY: c_int = 23;
    const DROP_CAPABILITY: c_int = 24;
    const SECURITY: c_int = 27;
    const AMBIENT_CAPABILITIES: c_int = 47;
    const CLEAR: c_int = 4;
    const HAS_ONE: c_int = 1;
    const HOW_TIME_IS_COUNTED: c_int = 13;
    const COUNT_TIME: c_int = 14;
    const EXACTLY: u64 = 0;
    const ENDS_AT_BROKEN_MEMORY: c_int = 34;
    const AS_THE_SYSTEM_SAYS: c_int = 2;
    const GUESSES: c_int = 52;
    const GUESSES_FREELY: c_int = 2;
    const HELPS_WITH_DISKS: c_int = 58;
    let number = || Some(a.int(1).cast_unsigned()).filter(|&number| number < COUNT).ok_or(EINVAL);
    const SET_NAME: c_int = 15;
    const NAME: c_int = 16;
    const SET_TIMER_SLACK: c_int = 29;
    const TIMER_SLACK: c_int = 30;
    const SET_NO_NEW_PRIVILEGES: c_int = 38;
    const HAS_NO_NEW_PRIVILEGES: c_int = 39;
    const SET_TRACER: c_int = 0x5961_6D61;
    const STOP_COUNTING_EVENTS: c_int = 31;
    const COUNT_EVENTS: c_int = 32;
    const SET_ADOPTS_ORPHANS: c_int = 36;
    const ADOPTS_ORPHANS: c_int = 37;
    const SET_ONLY_SMALL_PAGES: c_int = 41;
    const ONLY_SMALL_PAGES: c_int = 42;
    let process = a.process()?;
    match a.int(0) {
        SET_SIGNAL_WHEN_PARENT_ENDS if a.int(1) == 0 || Signal::new(a.int(1)).is_some() => {
            process.set_signal_when_parent_ends(a.int(1))
        }
        SIGNAL_WHEN_PARENT_ENDS => a.write(1, process.signal_when_parent_ends())?,
        CAN_BE_TRACED => return Ok((!process.is_private()).into()),
        HAS_NO_NEW_PRIVILEGES => return Ok(identity::of(process).never_gains.into()),
        KEEPS_CAPABILITIES => return Ok(identity::of(process).capabilities.are_kept.into()),
        KEEP_CAPABILITIES if a.word(1) <= 1 => {
            identity::change(process, |identity| identity.capabilities.are_kept = a.word(1) == 1);
        }
        HAS_CAPABILITY => return Ok((identity::of(process).capabilities.bounding >> number()? & 1) as c_int),
        DROP_CAPABILITY => {
            let number = number()?;
            identity::change(process, |identity| identity.capabilities.drop_for_programs(number))?;
        }
        SECURITY => {}
        AMBIENT_CAPABILITIES if a.int(1) == CLEAR => {}
        AMBIENT_CAPABILITIES if a.int(1) == HAS_ONE && number()? < 41 => return Ok(0),
        SET_CAN_BE_TRACED if a.word(1) <= 1 => process.make_private(a.word(1) == 0),
        // Nothing here counts events for a program, so there is nothing to stop or to go on with.
        STOP_COUNTING_EVENTS | COUNT_EVENTS => {}
        SET_ADOPTS_ORPHANS => process.adopt_orphans(a.word(1) != 0),
        ADOPTS_ORPHANS => a.write(1, c_int::from(process.adopts_orphans()))?,
        SET_ONLY_SMALL_PAGES if [2, 3, 4].iter().all(|&at| a.word(at) == 0) => {
            process.use_only_small_pages(a.word(1) != 0)
        }
        ONLY_SMALL_PAGES if [1, 2, 3, 4].iter().all(|&at| a.word(at) == 0) => {
            return Ok(process.has_only_small_pages().into());
        }
        SET_NAME => rename_own_thread(process, &a.text(1)?),
        NAME => a.write(1, own_name(names(process)).whole())?,
        TIMER_SLACK => return Ok(task::timer_slack_ns().try_into().unwrap_or(c_int::MAX)),
        SET_TIMER_SLACK => task::set_timer_slack_ns(a.word(1)),
        SET_NO_NEW_PRIVILEGES if a.word(1) == 1 => identity::change(process, |identity| identity.never_gains = true),
        SET_TRACER => {}
        HOW_TIME_IS_COUNTED => return Ok(EXACTLY as c_int),
        COUNT_TIME if a.word(1) == EXACTLY => {}
        ENDS_AT_BROKEN_MEMORY => return Ok(AS_THE_SYSTEM_SAYS),
        // Nothing here keeps the CPU from running ahead with the data of others, and nobody may believe that it does.
        GUESSES if a.word(1) <= 2 => return Ok(GUESSES_FREELY),
        HELPS_WITH_DISKS if [1, 2, 3, 4].iter().all(|&at| a.word(at) == 0) => return Ok(0),
        MODE_OF_FILTERS => return Ok(filters::mode_of(task::current()) as c_int),
        SET_FILTERS => filters::restrict_by_option(a)?,
        PASS_CALLS_BACK => filters::pass_back(a)?,
        _ => return Err(EINVAL),
    }
    Ok(0)
}

calls! {
    prctl 157 |a| => control(a)?;
}
