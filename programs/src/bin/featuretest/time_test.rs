use core::hint::spin_loop;
use core::sync::atomic::Ordering::Relaxed;
use core::sync::atomic::{AtomicI32, AtomicU32, AtomicU64};

use ulib::signal::{Details, Interrupted, handle, seen, watch};
use ulib::system::*;
use ulib::{sleep_ms, time, uptime_ms};

use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("nanosleep: it sleeps long enough", sleep_is_long_enough),
    ("clock_nanosleep: until a moment", sleep_until_moment),
    ("times: a process that works uses time", work_uses_time),
    ("alarm: again and again", alarm_repeats),
    ("setitimer: once, or first and then every", interval_timer_runs),
    ("POSIX timer: a signal with a value", timer_sends_value),
    ("fine clock: it is there and moves", fine_clock_moves),
    ("clock: it can be set, but not the time since the start", clock_can_be_set),
];

const ALARM: u32 = 14;

fn sleep_is_long_enough() -> Outcome {
    let start = uptime_ms();
    sleep(0, 200_000_000);
    check(uptime_ms() - start >= 180, "it woke up too early")
}

fn sleep_until_moment() -> Outcome {
    const STEP_NS: u64 = 10_000_000;
    check(clock_step(CLOCK_MONOTONIC) == Some(STEP_NS), "the clock has another step")?;
    let sleep_until = |ms: u64| {
        let start = uptime_ms();
        sleep_by_clock(CLOCK_MONOTONIC, TIMER_ABSTIME, (ms / 1000) as i64, (ms % 1000 * 1_000_000) as i64);
        uptime_ms() - start
    };
    check(sleep_until(uptime_ms() + 150) >= 130, "it woke up too early")?;
    check(sleep_until(uptime_ms().saturating_sub(1000)) <= 50, "it waited for a moment in the past")
}

fn work_uses_time() -> Outcome {
    let used = || {
        let mut times = tms::empty();
        processor_times(&mut times).map(|_| times.tms_utime)
    };
    let (start, before) = (uptime_ms(), expect(used(), "time")?);
    while uptime_ms() - start < 500 {
        (0..10_000).for_each(|_| spin_loop());
    }
    check(used().is_some_and(|now| now > before), "its time does not rise")
}

fn alarm_repeats() -> Outcome {
    const EVERY_100_MS: u64 = 10;
    watch(ALARM);
    alarm(EVERY_100_MS);
    let start = uptime_ms();
    while uptime_ms() - start < 550 {}
    alarm(0);
    check((2..=7).contains(&seen(ALARM)), "it came too often or not often enough")
}

fn interval_timer_runs() -> Outcome {
    let count_after = |ms| {
        let (start, before) = (uptime_ms(), seen(ALARM));
        while uptime_ms() - start < ms {}
        seen(ALARM) - before
    };
    watch(ALARM);
    set_interval(15, 0);
    check(count_after(500) == 1, "a single one did not come once")?;
    set_interval(10, 30);
    let (mut rest, mut every) = (0, 0);
    interval(&mut rest, &mut every);
    check((1..=10).contains(&rest) && every == 30, "it says something else")?;
    check(count_after(250) == 1, "the first did not come first")?;
    check(count_after(250) == 1, "the second did not come later")?;
    set_interval(0, 0);
    Ok(())
}

fn timer_sends_value() -> Outcome {
    const VALUE: u64 = 0x7E57;
    static COUNT: AtomicU32 = AtomicU32::new(0);
    static ORIGIN: AtomicI32 = AtomicI32::new(0);
    static SEEN_VALUE: AtomicU64 = AtomicU64::new(0);
    extern "C" fn note(_: i32, details: &Details, _: &Interrupted) {
        COUNT.fetch_add(1, Relaxed);
        ORIGIN.store(details.origin, Relaxed);
        SEEN_VALUE.store(details.value, Relaxed);
    }
    handle(SIGRTMIN, false, note);
    let timer = expect(new_timer(CLOCK_MONOTONIC, SIGRTMIN, VALUE), "timer")? as i32;
    check(set_timer(timer, 0, 40, 40).is_some(), "it cannot be set")?;
    let start = uptime_ms();
    while uptime_ms() - start < 1000 && COUNT.load(Relaxed) < 3 {
        let_others_run();
    }
    check(timer_rest(timer).is_some_and(|rest| rest <= 60), "it needs too long for the next one")?;
    remove_timer(timer);
    sleep_ms(50);
    let count = COUNT.load(Relaxed);
    sleep_ms(150);
    check(count >= 3 && COUNT.load(Relaxed) == count, "it came too seldom, or after its end")?;
    check(ORIGIN.load(Relaxed) == SI_TIMER && SEEN_VALUE.load(Relaxed) == VALUE, "it brought another value")
}

fn fine_clock_moves() -> Outcome {
    let [now, ticks_per_second, is_there] = [0, 1, 3].map(|what| move || high_clock(what).unwrap_or(0));
    check(is_there() == 1, "it is missing")?;
    check((1_000_000..=1_000_000_000).contains(&ticks_per_second()), "it has a strange speed")?;
    let start = now();
    sleep_ms(50);
    let slept_ms = (now() - start) / 1_000_000;
    check(slept_ms >= 40, "it is too slow")?;
    let start = now();
    check(now() > start, "it stands still")
}

fn clock_can_be_set() -> Outcome {
    const MOMENT: i64 = 1_700_000_000;
    let before = time::clock();
    check(set_clock(CLOCK_REALTIME, MOMENT, 0).is_some(), "it cannot be set")?;
    sleep_ms(20);
    let after = time::clock();
    set_clock(CLOCK_REALTIME, before.seconds_since_1970.cast_signed(), before.nanoseconds.into());
    check((0..=2).contains(&(after.seconds_since_1970.cast_signed() - MOMENT)), "it shows another time")?;
    check(after.since_boot_ns > before.since_boot_ns, "the time since the start does not grow")?;
    check(set_clock(CLOCK_MONOTONIC, 0, 0).is_none(), "the time since the start can be set")
}
