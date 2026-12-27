use core::ffi::c_int;

use super::errors::*;
use super::time::{NS_PER_SECOND, Time, ms_rounded_up, now_ms, time_of};
use super::{Arguments, calls};
use crate::signals::Signal;
use crate::signals::timers::{self, Tells};

const REAL_TIME: c_int = 0;
const ALARM: c_int = 14;

const TELLS_PROCESS: c_int = 0;
const TELLS_NOBODY: c_int = 1;
const TELLS_THREAD: c_int = 4;

type Wish = [c_int; 5];

fn whom(a: &Arguments, [_, _, signal, how, thread]: Wish) -> Result<Tells, Errno> {
    let signal = || Signal::new(signal).ok_or(EINVAL);
    match how {
        TELLS_NOBODY => Ok(Tells::Nobody),
        TELLS_PROCESS => Ok(Tells::Process(signal()?)),
        TELLS_THREAD if a.process()?.nice(Some(thread)).is_some() => Ok(Tells::Thread(signal()?, thread)),
        _ => Err(EINVAL),
    }
}

fn create(a: &Arguments) -> Result<(), Errno> {
    const CLOCKS: [c_int; 5] = [REAL_TIME, 1, 7, 8, 9];
    if !CLOCKS.contains(&a.int(0)) {
        return Err(EINVAL);
    }
    a.can_write::<c_int>(2)?;
    let (tells, value) = if a.has(1) {
        let wish = a.read::<Wish>(1)?;
        (whom(a, wish)?, Some(u64::from(wish[0].cast_unsigned()) | u64::from(wish[1].cast_unsigned()) << 32))
    } else {
        (Tells::Process(Signal::new(ALARM).ok_or(EINVAL)?), None)
    };
    let id = timers::add(a.process()?, tells, value, a.int(0) == REAL_TIME).ok_or(EAGAIN)?;
    a.write(2, id)
}

fn shown(id: c_int) -> Result<[Time; 2], Errno> {
    let [left, interval] = timers::left_and_interval_ms(id).ok_or(EINVAL)?;
    Ok([interval, left].map(|ms| time_of(ms.cast_signed())))
}

fn set(a: &Arguments) -> Result<(), Errno> {
    const ABSOLUTE: u64 = 1;
    let (id, times) = (a.int(0), a.read::<[Time; 2]>(2)?);
    if !times.iter().all(|[seconds, ns]| *seconds >= 0 && (0..NS_PER_SECOND).contains(ns)) {
        return Err(EINVAL);
    }
    let [interval, first] = times.map(ms_rounded_up);
    let before = shown(id)?;
    let delay = match times[1] {
        [0, 0] => 0,
        _ if a.flag(1, ABSOLUTE) => (first - now_ms(timers::is_real_time(id).ok_or(EINVAL)?)).max(1),
        _ => first,
    };
    timers::timer_settime(id, 0, delay.cast_unsigned(), interval.cast_unsigned());
    a.write_if_wanted(3, before)
}

calls! {
    timer_create 222 |a| => create(a)?;
    timer_settime 223 |a| => set(a)?;
    timer_gettime 224 |a| => a.write(1, shown(a.int(0))?)?;
    timer_getoverrun 225 |a| => timers::missed(a.int(0)).ok_or(EINVAL)? as c_int;
    timer_delete 226 |a| => if timers::timer_delete(a.int(0)) < 0 { Err(EINVAL)? };
}
