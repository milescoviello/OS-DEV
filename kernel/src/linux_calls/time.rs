use super::descriptors::set_flags;
use super::errors::*;
use super::files::{CLOSE_AT_EXEC, DO_NOT_WAIT};
use super::permissions::check_can;
use super::{Arguments, calls};
use crate::descriptors::programs as open_files;
use crate::memory::PAGE;
use crate::memory::space::working_set;
use crate::processes::Process;
use crate::processes::capabilities::Capability::SetClock;
use crate::processes::usage::Used;
use crate::signals::timers::{self, Clock};
use crate::task;
use crate::timer::{self, Deadline, clock_chip};
use crate::wait::is_interrupted;

const REAL_TIME: i32 = 0;
pub const MS_PER_SECOND: i64 = 1000;
pub const NS_PER_MS: i64 = 1_000_000;
pub const NS_PER_SECOND: i64 = 1_000_000_000;
const US_PER_SECOND: i64 = 1_000_000;
const US_PER_TICK: u64 = US_PER_SECOND as u64 / timer::HZ;

pub type Time = [i64; 2];

pub fn now_seconds() -> i64 {
    clock_chip::seconds().into()
}

pub fn now_ms(is_real_time: bool) -> i64 {
    let ms = timer::ms().cast_signed();
    if is_real_time { now_seconds() * MS_PER_SECOND + ms % MS_PER_SECOND } else { ms }
}

pub fn ms_of([seconds, ns]: Time) -> i64 {
    seconds.saturating_mul(MS_PER_SECOND).saturating_add(ns / NS_PER_MS)
}

pub fn ms_rounded_up([seconds, ns]: Time) -> i64 {
    ms_of([seconds, ns.saturating_add(NS_PER_MS - 1)])
}

fn ns_of([seconds, ns]: Time) -> Result<u64, Errno> {
    if seconds < 0 || !(0..NS_PER_SECOND).contains(&ns) {
        return Err(EINVAL);
    }
    Ok(seconds.saturating_mul(NS_PER_SECOND).saturating_add(ns).cast_unsigned())
}

/// The kernel counts every wait on the clock that starts with it.
pub fn end_of_wait(time: Time, is_absolute: bool, is_real_time: bool) -> Result<Deadline, Errno> {
    let ns = ns_of(time)?;
    let start = u64::from(clock_chip::seconds_at_start()) * NS_PER_SECOND.cast_unsigned();
    Ok(match (is_absolute, is_real_time) {
        (false, _) => Deadline::after_ns(ns),
        (true, false) => Deadline::at_ns(ns),
        (true, true) => Deadline::at_ns(ns.saturating_sub(start)),
    })
}

pub fn time_of(ms: i64) -> Time {
    [ms / MS_PER_SECOND, ms % MS_PER_SECOND * NS_PER_MS]
}

fn time_of_ns(ns: u64) -> Time {
    [(ns / NS_PER_SECOND as u64).cast_signed(), (ns % NS_PER_SECOND as u64).cast_signed()]
}

/// Seconds and their fraction come from one look at the clock. From two, the time can jump by a second and back.
fn real_time() -> Time {
    let [seconds, ns] = time_of_ns(timer::ns());
    [i64::from(clock_chip::seconds_at_start()) + seconds, ns]
}

fn time_of_day() -> [i64; 2] {
    let [seconds, ns] = real_time();
    [seconds, ns / 1000]
}

/// The clock of one thread or process has its number in the upper bits, turned around, and 0 is the caller.
fn cycles_of(process: Process, clock: i32) -> Option<u64> {
    const OF_PROCESS: i32 = 2;
    const OF_THREAD: i32 = 6;
    let id = !(clock >> 3);
    match clock & 7 {
        OF_PROCESS if id == 0 => Some(process.used().cycles),
        OF_PROCESS => Process::find(id).map(|process| process.used().cycles),
        OF_THREAD if id == 0 => Some(task::cycles_used()),
        OF_THREAD => {
            process.with_tasks(|mut tasks| Iterator::find(&mut tasks, |task| task.id == id).map(task::cycles_used_by))
        }
        _ => None,
    }
}

fn now(process: Process, clock: i32) -> Result<Time, Errno> {
    let ns = timer::ns();
    match clock {
        0 | 5 | 8 | 11 => Ok(real_time()),
        1 | 4 | 6 | 7 | 9 => Ok(time_of_ns(ns)),
        2 => Ok(time_of_ns(timer::ns_of_cycles(process.used().cycles))),
        3 => Ok(time_of_ns(timer::ns_of_cycles(task::cycles_used()))),
        _ if clock < 0 => Ok(time_of_ns(timer::ns_of_cycles(cycles_of(process, clock).ok_or(EINVAL)?))),
        _ => Err(EINVAL),
    }
}

fn resolution(a: &Arguments) -> Result<(), Errno> {
    now(a.process()?, a.int(0))?;
    a.write_if_wanted(1, [0, timer::resolution_ns().cast_signed()])
}

fn sleep_on(a: &Arguments) -> Result<(), Errno> {
    let clock = a.int(0);
    now(a.process()?, clock)?;
    // Time on these passes only while the program runs.
    if matches!(clock, 2 | 3) || clock < 0 {
        return Err(EOPNOTSUPP);
    }
    sleep(a, clock, a.flag(1, 1), 2)
}

fn sleep(a: &Arguments, clock: i32, is_absolute: bool, times_at: usize) -> Result<(), Errno> {
    let end = end_of_wait(a.read::<Time>(times_at)?, is_absolute, clock == REAL_TIME)?;
    while !end.is_over() {
        if is_interrupted() {
            if !is_absolute {
                a.write_if_wanted(times_at + 1, time_of_ns(end.left_ns()))?;
            }
            return Err(EINTR);
        }
        task::sleep_until(end);
    }
    Ok(())
}

fn set_alarm(a: &Arguments) -> u64 {
    let [left, _] = timers::ticks_and_interval_of_alarm();
    timers::setitimer(u64::from(a.word(0) as u32) * timer::HZ, 0);
    left.div_ceil(timer::HZ)
}

fn interval_timer(clock: Clock) -> [Time; 2] {
    let time_of = |ticks: u64| {
        let us = (ticks * US_PER_TICK).cast_signed();
        [us / US_PER_SECOND, us % US_PER_SECOND]
    };
    let [left, interval] = timers::ticks_and_interval(clock);
    [interval, left].map(time_of)
}

fn clock_of_interval_timer(a: &Arguments) -> Result<Clock, Errno> {
    [Clock::Real, Clock::OfProgram, Clock::OfProcess].get(a.word(0) as usize).copied().ok_or(EINVAL)
}

fn set_interval_timer(a: &Arguments) -> Result<(), Errno> {
    let clock = clock_of_interval_timer(a)?;
    let [interval, first] = if a.has(1) { a.read::<[Time; 2]>(1)? } else { [[0; 2]; 2] };
    let ticks_of = |[seconds, us]: Time| {
        let us = Some(us).filter(|us| (0..US_PER_SECOND).contains(us)).and_then(|us| u64::try_from(us).ok())?;
        let whole = u64::try_from(seconds).ok()?.checked_mul(timer::HZ)?;
        whole.checked_add(us.div_ceil(US_PER_TICK))
    };
    let (interval, first) = (ticks_of(interval).ok_or(EINVAL)?, ticks_of(first).ok_or(EINVAL)?);
    a.write_if_wanted(2, interval_timer(clock))?;
    timers::set_interval_timer(clock, first, interval);
    Ok(())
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
    open_files::timer_interval_and_left_ns(number).map(|times| times.map(time_of_ns))
}

fn set_timer(a: &Arguments) -> Result<(), Errno> {
    const ABSOLUTE: u64 = 1;
    const CANCEL_ON_CHANGE: u64 = 2;
    let number = a.int(0);
    let [interval, first] = a.read::<[Time; 2]>(2)?;
    if a.word(1) & !(ABSOLUTE | CANCEL_ON_CHANGE) != 0 {
        return Err(EINVAL);
    }
    let end = end_of_wait(first, a.flag(1, ABSOLUTE), open_files::follows_the_clock(number))?;
    let interval_ns = ns_of(interval)?;
    a.write_if_wanted(3, timer_times(number).ok_or(EINVAL)?)?;
    open_files::set_timer(number, (first != [0, 0]).then_some(end), interval_ns).ok_or(EINVAL)
}

fn show_timer(a: &Arguments) -> Result<(), Errno> {
    a.can_write::<[Time; 2]>(1)?;
    a.write(1, timer_times(a.int(0)).ok_or(EBADF)?)
}

fn set_clock(clock: i32, [seconds, _]: Time) -> Result<(), Errno> {
    if clock != REAL_TIME {
        return Err(EINVAL);
    }
    clock_chip::set(u32::try_from(seconds).map_err(|_| EINVAL)?);
    Ok(())
}

fn usage(a: &Arguments) -> Result<(), Errno> {
    const CHILDREN: i32 = -1;
    const THREAD: i32 = 1;
    let process = a.process()?;
    let mut shown = match a.int(0) {
        0 => shown_usage(&process.used()),
        // SAFETY: the running task stays while it runs.
        THREAD => shown_usage(&unsafe { task::current().as_ref() }.map_or(Used::default(), Used::by)),
        CHILDREN => shown_usage(&process.used_by_children()),
        _ => return Err(EINVAL),
    };
    if a.int(0) != CHILDREN {
        const LARGEST_IN_MEMORY: usize = 4;
        shown[LARGEST_IN_MEMORY] = (working_set(process.root()).resident * PAGE / 1024) as i64;
    }
    a.write(1, shown)
}

pub fn shown_usage(used: &Used) -> [i64; 18] {
    let mut usage = [0; 18];
    let times = used.user_and_system_ns().map(time_of_ns);
    for (place, [seconds, ns]) in usage.as_chunks_mut::<2>().0.iter_mut().zip(times) {
        *place = [seconds, ns / 1000];
    }
    (usage[8], usage[9]) = (used.minor_faults.cast_signed(), used.major_faults.cast_signed());
    (usage[16], usage[17]) = (used.waits.cast_signed(), used.interruptions.cast_signed());
    usage
}

fn times(a: &Arguments) -> Result<i64, Errno> {
    let process = a.process()?;
    let ticks = |ns: u64| (ns / (timer::TICK_MS * 1_000_000)).cast_signed();
    let [own, children] = [process.used(), process.used_by_children()].map(|used| used.user_and_system_ns().map(ticks));
    a.write_if_wanted(0, [own, children])?;
    Ok(timer::ticks().cast_signed())
}

calls! {
    nanosleep 35 waits |a| => sleep(a, 1, false, 0)?;
    getitimer 36 |a| => a.write(1, interval_timer(clock_of_interval_timer(a)?))?;
    alarm 37 |a| => set_alarm(a);
    setitimer 38 |a| => set_interval_timer(a)?;
    gettimeofday 96 |a| => { a.write_if_wanted(0, time_of_day())?; a.write_if_wanted(1, [0i32; 2])? };
    getrusage 98 |a| => usage(a)?;
    times 100 |a| => times(a)?;
    time 201 |a| => { a.write_if_wanted(0, now_seconds())?; now_seconds() };
    settimeofday 164 |a| => { check_can(a.process()?, SetClock)?; if a.has(0) { set_clock(REAL_TIME, a.read::<Time>(0)?)? } };
    clock_settime 227 |a| => { check_can(a.process()?, SetClock)?; set_clock(a.int(0), a.read::<Time>(1)?)? };
    clock_gettime 228 |a| => a.write(1, now(a.process()?, a.int(0))?)?;
    clock_getres 229 |a| => resolution(a)?;
    clock_nanosleep 230 waits |a| => sleep_on(a)?;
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
