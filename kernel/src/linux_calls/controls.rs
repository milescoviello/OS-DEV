use core::ffi::c_int;

use super::errors::*;
use super::{Arguments, calls};
use crate::processes::identity;
use crate::processes::names::{names, own_name, rename_own_thread};
use crate::signals::Signal;

/// No program has capabilities, so it may give up or keep all of them, but not get one. A Linux without seccomp refuses
/// its options in the same way.
fn control(a: &Arguments) -> Result<c_int, Errno> {
    const SET_SIGNAL_WHEN_PARENT_ENDS: c_int = 1;
    const SIGNAL_WHEN_PARENT_ENDS: c_int = 2;
    const CAN_BE_TRACED: c_int = 3;
    const SET_CAN_BE_TRACED: c_int = 4;
    const KEEPS_CAPABILITIES: c_int = 7;
    const KEEP_CAPABILITIES: c_int = 8;
    const HAS_CAPABILITY: c_int = 23;
    const DROP_CAPABILITY: c_int = 24;
    const CAPABILITIES: core::ops::RangeInclusive<c_int> = 0..=40;
    const SET_NAME: c_int = 15;
    const NAME: c_int = 16;
    const SET_TIMER_SLACK: c_int = 29;
    const TIMER_SLACK: c_int = 30;
    const SET_NO_NEW_PRIVILEGES: c_int = 38;
    const HAS_NO_NEW_PRIVILEGES: c_int = 39;
    const SET_TRACER: c_int = 0x5961_6D61;
    const USUAL_SLACK_NS: c_int = 50_000;
    let process = a.process()?;
    match a.int(0) {
        SET_SIGNAL_WHEN_PARENT_ENDS if a.int(1) == 0 || Signal::new(a.int(1)).is_some() => {
            process.set_signal_when_parent_ends(a.int(1))
        }
        SIGNAL_WHEN_PARENT_ENDS => a.write(1, process.signal_when_parent_ends())?,
        CAN_BE_TRACED => return Ok(1),
        HAS_NO_NEW_PRIVILEGES => return Ok(identity::of(process).never_gains.into()),
        KEEPS_CAPABILITIES => {}
        SET_CAN_BE_TRACED | KEEP_CAPABILITIES if a.word(1) <= 1 => {}
        HAS_CAPABILITY | DROP_CAPABILITY if CAPABILITIES.contains(&a.int(1)) => {}
        SET_NAME => rename_own_thread(process, &a.text(1)?),
        NAME => a.write(1, own_name(names(process)).whole())?,
        TIMER_SLACK => return Ok(USUAL_SLACK_NS),
        SET_NO_NEW_PRIVILEGES if a.word(1) == 1 => identity::change(process, |identity| identity.never_gains = true),
        SET_TIMER_SLACK | SET_TRACER => {}
        _ => return Err(EINVAL),
    }
    Ok(0)
}

calls! {
    prctl 157 |a| => control(a)?;
}
