use std::hint::black_box;
use std::thread::{scope, sleep};
use std::time::{Duration, Instant};

use crate::linux::Ending::Exit;
use crate::linux::{EINVAL, EPERM, in_child, result};
use crate::report::Report;
use crate::waits::{Time, clock_gettime, raw_call, syscall};

const REAL_TIME: i32 = 0;
const OF_PROCESS: i32 = 2;
const OF_THREAD: i32 = 3;
const COARSE_REAL_TIME: i32 = 5;

unsafe extern "C" {
    fn sched_setaffinity(id: i32, len: usize, mask: *const u64) -> i32;
    fn sched_getaffinity(id: i32, len: usize, mask: *mut u64) -> i32;
    fn getrusage(of: i32, usage: *mut [i64; 18]) -> i32;
    fn times(times: *mut [i64; 4]) -> i64;
    fn gettimeofday(time: *mut [i64; 2], zone: usize) -> i32;
}

fn read(clock: i32) -> Result<Duration, i32> {
    let mut time = Time::default();
    // SAFETY: the kernel writes one time.
    result(unsafe { clock_gettime(clock, &mut time) })?;
    Ok(time.into())
}

fn time_of_day() -> Duration {
    let mut time = [0; 2];
    // SAFETY: the kernel writes one time.
    unsafe { gettimeofday(&mut time, 0) };
    Duration::from_micros((time[0] * 1_000_000 + time[1]) as u64)
}

fn check_time_of_day(report: &mut Report) {
    const LONG: Duration = Duration::from_millis(1100);
    const US: Duration = Duration::from_micros(1);
    let (start, mut last, mut steps, mut wrong) = (Instant::now(), Duration::ZERO, 0, 0);
    while start.elapsed() < LONG {
        let [before, now, after] =
            [read(REAL_TIME).expect("the clock"), time_of_day(), read(REAL_TIME).expect("the clock")];
        steps += u32::from(now > last);
        wrong += u32::from(now < last || now + US < before || now > after);
        last = now;
    }
    report.check_eq(wrong, 0, "gettimeofday tells the time of the clock and never goes back");
    report.check(steps > 5000, format!("...in small steps: {steps}"));
}

fn work(length: Duration) {
    let start = Instant::now();
    while start.elapsed() < length {
        black_box((0..1000_u64).fold(0, |sum, at| black_box(sum ^ at)));
    }
}

fn used(run: impl FnOnce()) -> [Duration; 2] {
    let read = || [OF_THREAD, OF_PROCESS].map(|clock| read(clock).expect("clock_gettime"));
    let before = read();
    run();
    let after = read();
    [after[0] - before[0], after[1] - before[1]]
}

fn used_by_children() -> [Duration; 2] {
    const CHILDREN: i32 = -1;
    const US_PER_TICK: u64 = 10_000;
    let (mut usage, mut ticks) = ([0; 18], [0; 4]);
    // SAFETY: the kernel writes one structure for each.
    let _now = unsafe { (getrusage(CHILDREN, &mut usage), times(&mut ticks)) };
    let us = |[seconds, us]: [i64; 2]| Duration::from_micros((seconds * 1_000_000 + us) as u64);
    let from_ticks = Duration::from_micros((ticks[2] + ticks[3]) as u64 * US_PER_TICK);
    [us([usage[0], usage[1]]) + us([usage[2], usage[3]]), from_ticks]
}

fn check_children(report: &mut Report) {
    const LONG: Duration = Duration::from_millis(120);
    const HALF: Duration = Duration::from_millis(60);
    let before = used_by_children();
    let ended = in_child(|| {
        work(LONG);
        in_child(|| {
            work(LONG);
            0
        })
        .wait();
        0
    })
    .wait();
    let after = used_by_children();
    let [usage, ticks] = [0, 1].map(|at| after[at] - before[at]);
    report.check_eq(ended, Exit(0), "a child works and has a child that works");
    report
        .check(usage > 3 * HALF && usage < 3 * LONG, format_args!("the parent is told how long both took: {usage:?}"));
    report.check(ticks > 3 * HALF && ticks < 3 * LONG, format_args!("...and in ticks: {ticks:?}"));
}

fn check_adjustments(report: &mut Report) {
    const ADJUST: i64 = 159;
    const WORDS: usize = 26;
    const FREQUENCY: u64 = 2;
    const TICK: u64 = 0x4000;
    const FREQUENCY_AT: usize = 2;
    const SECONDS_AT: usize = 9;
    const TICK_AT: usize = 11;
    let adjust = |words: &mut [u64; WORDS]| raw_call(ADJUST, [words.as_mut_ptr().addr(), 0, 0, 0]);
    let mut words = [0; WORDS];
    let answer = adjust(&mut words);
    let is_now = words[SECONDS_AT].abs_diff(read(REAL_TIME).expect("the clock").as_secs()) < 2;
    report.check(answer.is_ok() && is_now, format_args!("adjtimex tells the time: {answer:?}"));
    let before = words;
    (words[0], words[TICK_AT]) = (TICK, 20_000);
    match adjust(&mut words) {
        Err(EPERM) => return report.say("needs root, who can change the clock"),
        answer => report.check_eq(answer, Err(EINVAL), "a clock cannot go twice as fast"),
    }
    const TENTH_FASTER: u64 = 11_000;
    let start = Instant::now();
    let pass = |words: &mut [u64; WORDS]| {
        words[0] = TICK | FREQUENCY;
        adjust(words).expect("root");
        sleep(Duration::from_millis(50));
        // SAFETY: every x86-64 CPU has the counter.
        let count = || unsafe { std::arch::x86_64::_rdtsc() };
        let (cycles, time) = (count(), start.elapsed());
        sleep(Duration::from_millis(300));
        (start.elapsed() - time).as_secs_f64() / (count() - cycles) as f64
    };
    (words[TICK_AT], words[FREQUENCY_AT]) = (TENTH_FASTER, 0);
    let fast = pass(&mut words);
    words = before;
    let usual = pass(&mut words);
    report.check((1.09..1.11).contains(&(fast / usual)), format_args!("...but a tenth faster: {:.3}", fast / usual));
}

fn check_steadiness(report: &mut Report) {
    const LONG: Duration = Duration::from_millis(1500);
    const LONGEST_LOOK: u64 = 200_000;
    // SAFETY: every x86-64 CPU has the counter.
    let count = || unsafe { std::arch::x86_64::_rdtsc() };
    let start = Instant::now();
    let mut looks = Vec::new();
    while start.elapsed() < LONG {
        let before = count();
        let time = start.elapsed();
        let after = count();
        if after - before < LONGEST_LOOK {
            looks.push((before as f64, time.as_secs_f64()));
        }
    }
    let ((first, at_first), (last, at_last)) = (looks[0], looks[looks.len() - 1]);
    let rate = (at_last - at_first) / (last - first);
    let off = |&(count, time): &(f64, f64)| (at_first + (count - first) * rate - time).abs();
    let most = looks.iter().map(off).fold(0.0, f64::max);
    report.check(most < 0.002, format_args!("the clock goes on evenly: at most {:.3} ms off", most * 1000.0));
}

/// A thread that starts while another one asks must not count from the start of the machine.
fn check_new_threads(report: &mut Report) {
    const LONG: Duration = Duration::from_millis(1000);
    let start = Instant::now();
    let threads = std::thread::available_parallelism().map_or(1, usize::from) as u32;
    let mut most = Duration::ZERO;
    scope(|scope| {
        scope.spawn(|| {
            while start.elapsed() < LONG {
                drop(std::thread::spawn(|| ()).join());
            }
        });
        let before = read(OF_PROCESS).expect("the clock");
        while start.elapsed() < LONG {
            let used = read(OF_PROCESS).expect("the clock").saturating_sub(before);
            most = most.max(used.saturating_sub(start.elapsed() * threads));
        }
    });
    report.check(most < Duration::from_millis(100), format_args!("new threads begin to count at 0: {most:?} too much"));
}

pub fn check(report: &mut Report) {
    check_time_of_day(report);
    check_steadiness(report);
    check_adjustments(report);
    check_new_threads(report);
    check_children(report);
    const LONG: Duration = Duration::from_millis(60);
    const HALF: Duration = Duration::from_millis(30);
    let [real, coarse] = [REAL_TIME, COARSE_REAL_TIME].map(|clock| read(clock).unwrap_or_default());
    report.check(real.abs_diff(coarse) < Duration::from_secs(1), "the coarse clock tells the same time");
    report.check_eq(read(99).err(), Some(EINVAL), "a clock that does not exist is EINVAL");
    let [asleep, _] = used(|| sleep(LONG));
    report.check(asleep < HALF, format_args!("a thread that sleeps uses no time of the processor: {asleep:?}"));
    let [busy, _] = used(|| work(LONG));
    report.check(busy > HALF && busy < 2 * LONG, format_args!("one that works does: {busy:?}"));
    let [own, all] = used(|| scope(|scope| drop(scope.spawn(|| work(LONG)).join())));
    report.check(own < HALF && all > HALF, format_args!("the process has the time of its threads: {all:?}"));
    let mut before = 0_u64;
    // SAFETY: both calls get the eight bytes that they ask for.
    let (set, now) = unsafe {
        let mut now = 0_u64;
        sched_getaffinity(0, 8, &mut before);
        let first = before.isolate_lowest_one();
        let set = result(sched_setaffinity(0, 8, &first));
        sched_getaffinity(0, 8, &mut now);
        sched_setaffinity(0, 8, &before);
        (set, now)
    };
    report.check(set.is_ok() && now.count_ones() == 1, "a thread can keep to one processor");
    const BARRIER: i64 = 324;
    let [query, register, order] = [0, 1 << 4, 1 << 3];
    // SAFETY: these commands take no memory.
    let answers = [query, register, order].map(|command| unsafe { syscall(BARRIER, command, 0) });
    let is_known = answers[0] & (register | order) == register | order;
    report.check(is_known && answers[1..] == [0, 0], "one thread can order the memory of all others");
}
