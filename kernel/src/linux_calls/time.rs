use core::sync::atomic::{AtomicI64, Ordering::Relaxed};

use super::descriptors::set_flags;
use super::errors::*;
use super::files::{CLOSE_AT_EXEC, DO_NOT_WAIT};
use super::{Arguments, calls};
use crate::descriptors::programs as open_files;
use crate::task;
use crate::timer::{self, clock_chip};

const REAL_TIME: i32 = 0;
const MS_PER_SECOND: i64 = 1000;
const NS_PER_MS: i64 = 1_000_000;
const NS_PER_SECOND: i64 = 1_000_000_000;

pub type Time = [i64; 2];

/// Reading the clock chip is slow, so it is asked once.
pub fn now_seconds() -> i64 {
    static STARTED: AtomicI64 = AtomicI64::new(0);
    let running = (timer::ms() / 1000).cast_signed();
    if STARTED.load(Relaxed) == 0 {
        STARTED.store(i64::from(clock_chip::seconds()) - running, Relaxed);
    }
    STARTED.load(Relaxed) + running
}

pub fn now_ms(is_real_time: bool) -> i64 {
    let ms = timer::ms().cast_signed();
    if is_real_time { now_seconds() * MS_PER_SECOND + ms % MS_PER_SECOND } else { ms }
}

pub fn ms_of([seconds, ns]: Time) -> i64 {
    seconds.wrapping_mul(MS_PER_SECOND).wrapping_add(ns / NS_PER_MS)
}

pub fn ms_rounded_up([seconds, ns]: Time) -> i64 {
    ms_of([seconds, ns.wrapping_add(NS_PER_MS - 1)])
}

fn time_of(ms: i64) -> Time {
    [ms / MS_PER_SECOND, ms % MS_PER_SECOND * NS_PER_MS]
}

fn now(clock: i32) -> Time {
    let ns = timer::ns().cast_signed();
    [if clock == REAL_TIME { now_seconds() } else { ns / NS_PER_SECOND }, ns % NS_PER_SECOND]
}

fn sleep(a: &Arguments, clock: i32, is_absolute: bool, times_at: usize) -> Result<(), Errno> {
    const LONGEST_MS: i64 = 60_000;
    let asked = ms_rounded_up(a.read::<Time>(times_at)?);
    let ms = if is_absolute { asked.saturating_sub(now_ms(clock == REAL_TIME)) } else { asked };
    task::sleep_ms(ms.clamp(0, LONGEST_MS) as u64);
    a.write_if_wanted(times_at + 1, [0i64; 2])
}

fn new_timer(a: &Arguments) -> Result<i32, Errno> {
    let clock = a.int(0);
    if !matches!(clock, 0 | 1 | 7..=9) || a.word(1) & !(DO_NOT_WAIT | CLOSE_AT_EXEC) != 0 {
        return Err(EINVAL);
    }
    let number = open_files::new_timer().ok_or(EMFILE)?;
    open_files::follow_the_clock(number, matches!(clock, 0 | 8));
    set_flags(number, a.word(1));
    Ok(number)
}

fn timer_times(number: i32) -> Option<[Time; 2]> {
    open_files::timer_interval_and_rest(number).map(|times| times.map(time_of))
}

fn set_timer(a: &Arguments) -> Result<(), Errno> {
    const ABSOLUTE: u64 = 1;
    const CANCEL_ON_CHANGE: u64 = 2;
    const LONGEST_SECONDS: i64 = 1_000_000_000;
    let number = a.int(0);
    let times = a.read::<[Time; 2]>(2)?;
    let is_valid = |&[seconds, ns]: &Time| seconds >= 0 && (0..NS_PER_SECOND).contains(&ns);
    if !times.iter().all(is_valid) || a.word(1) & !(ABSOLUTE | CANCEL_ON_CHANGE) != 0 {
        return Err(EINVAL);
    }
    let [interval, first] = times.map(|[seconds, ns]| ms_rounded_up([seconds.min(LONGEST_SECONDS), ns]));
    let is_real_time = open_files::follows_the_clock(number);
    let delay = match times[1] {
        [0, 0] => 0,
        _ if a.flag(1, ABSOLUTE) => (first - now_ms(is_real_time)).max(1),
        _ => first,
    };
    a.write_if_wanted(3, timer_times(number).ok_or(EINVAL)?)?;
    open_files::set_timer(number, delay, interval).ok_or(EINVAL)
}

fn show_timer(a: &Arguments) -> Result<(), Errno> {
    a.can_write::<[Time; 2]>(1)?;
    a.write(1, timer_times(a.int(0)).ok_or(EBADF)?)
}

fn usage(a: &Arguments) -> Result<(), Errno> {
    let [seconds, ns] = time_of(timer::ms().cast_signed());
    let mut usage = [0i64; 18];
    (usage[0], usage[1]) = (seconds, ns / 1000);
    a.write(1, usage)
}

calls! {
    nanosleep 35 waits |a| => sleep(a, 1, false, 0)?;
    gettimeofday 96 |a| => a.write_if_wanted(0, [now_seconds(), timer::ms().cast_signed() % MS_PER_SECOND * 1000])?;
    getrusage 98 |a| => usage(a)?;
    time 201 |a| => { a.write_if_wanted(0, now_seconds())?; now_seconds() };
    clock_gettime 228 |a| => a.write(1, now(a.int(0)))?;
    clock_getres 229 |a| => a.write_if_wanted(1, [0, timer::resolution_ns().cast_signed()])?;
    clock_nanosleep 230 waits |a| => sleep(a, a.int(0), a.flag(1, 1), 2)?;
    timerfd_create 283 |a| => new_timer(a)?;
    timerfd_settime 286 |a| => set_timer(a)?;
    timerfd_gettime 287 |a| => show_timer(a)?;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_become_whole_ms() {
        assert_eq!(ms_of([2, 1_999_999]), 2001);
        assert_eq!(ms_rounded_up([2, 1_000_001]), 2002);
        assert_eq!(ms_rounded_up([0, 0]), 0);
        assert_eq!(time_of(2001), [2, 1_000_000]);
    }
}
