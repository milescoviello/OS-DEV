use core::ffi::c_int;

use super::errors::*;
use super::time::{Time, ns_at_start, ns_of, time_of_ns};
use super::{Arguments, calls};
use crate::signals::Signal;
use crate::signals::timers::{self, Measure, Tells};
use crate::task;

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

fn measure(clock: c_int) -> Result<Measure, Errno> {
    Ok(match clock {
        0 | 8 | 11 => Measure::RealTime,
        1 | 7 | 9 => Measure::Time,
        2 => Measure::UsedByProcess,
        3 => Measure::UsedByThread(task::id()),
        _ => return Err(EINVAL),
    })
}

fn create(a: &Arguments) -> Result<(), Errno> {
    let measure = measure(a.int(0))?;
    a.can_write::<c_int>(2)?;
    let (tells, value) = if a.has(1) {
        let wish = a.read::<Wish>(1)?;
        (whom(a, wish)?, Some(u64::from(wish[0].cast_unsigned()) | u64::from(wish[1].cast_unsigned()) << 32))
    } else {
        (Tells::Process(Signal::new(ALARM).ok_or(EINVAL)?), None)
    };
    let id = timers::add(a.process()?, tells, value, measure).ok_or(EAGAIN)?;
    a.write(2, id)
}

fn shown(id: c_int) -> Result<[Time; 2], Errno> {
    let [left, interval] = timers::left_and_interval_ns(id).ok_or(EINVAL)?;
    Ok([interval, left].map(time_of_ns))
}

fn set(a: &Arguments) -> Result<(), Errno> {
    const ABSOLUTE: u64 = 1;
    let (id, times) = (a.int(0), a.read::<[Time; 2]>(2)?);
    let (interval, first) = (ns_of(times[0])?, ns_of(times[1])?);
    let (measure, before) = (timers::measure_of(id).ok_or(EINVAL)?, shown(id)?);
    let next = match measure {
        Measure::RealTime if a.flag(1, ABSOLUTE) => first.saturating_sub(ns_at_start()),
        _ if a.flag(1, ABSOLUTE) => first,
        _ => measure.now_ns(a.process()?).saturating_add(first),
    };
    timers::set(id, (first > 0).then_some(next), interval);
    a.write_if_wanted(3, before)
}

calls! {
    timer_create 222 |a| => create(a)?;
    timer_settime 223 |a| => set(a)?;
    timer_gettime 224 |a| => a.write(1, shown(a.int(0))?)?;
    timer_getoverrun 225 |a| => timers::missed(a.int(0)).ok_or(EINVAL)? as c_int;
    timer_delete 226 |a| => if timers::timer_delete(a.int(0)) < 0 { Err(EINVAL)? };
}
