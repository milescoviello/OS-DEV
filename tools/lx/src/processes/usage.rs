use std::hint::black_box;
use std::os::raw::{c_int, c_long};
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering::Relaxed};
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

use crate::linux::*;
use crate::report::Report;
use crate::signals::{Context, on_signal};

const OWN: c_int = 0;
const THREAD: c_int = 1;
const CHILDREN: c_int = -1;

unsafe extern "C" {
    fn getrusage(who: c_int, usage: *mut [c_long; 18]) -> c_int;
    fn setitimer(which: c_int, new: *const [c_long; 4], old: *mut [c_long; 4]) -> c_int;
    fn getitimer(which: c_int, now: *mut [c_long; 4]) -> c_int;
    fn getppid() -> c_int;
    fn gettid() -> c_int;
}

struct Usage {
    user: Duration,
    system: Duration,
    kib: c_long,
    faults: c_long,
    waits: c_long,
}

fn usage(who: c_int) -> Usage {
    let mut usage = [0; 18];
    // SAFETY: the kernel writes one whole structure.
    assert_eq!(unsafe { getrusage(who, &raw mut usage) }, 0);
    let time = |at: usize| Duration::from_secs(usage[at] as u64) + Duration::from_micros(usage[at + 1] as u64);
    Usage { user: time(0), system: time(2), kib: usage[4], faults: usage[8], waits: usage[16] }
}

/// A virtual machine can lose its CPU in between, and that time belongs to nobody.
fn compute(time: Duration) {
    const LONGEST_STEP: Duration = Duration::from_millis(1);
    let (mut computed, mut number) = (Duration::ZERO, 1_u64);
    while computed < time {
        let start = Instant::now();
        (0..20_000).for_each(|_| number = black_box(number.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1)));
        computed += start.elapsed().min(LONGEST_STEP);
    }
}

fn call(time: Duration) {
    let start = Instant::now();
    while start.elapsed() < time {
        // SAFETY: changes nothing.
        (0..2000).for_each(|_| _ = unsafe { getppid() });
    }
}

fn check_times(report: &mut Report) {
    const WORK: Duration = Duration::from_millis(200);
    let share = |work: fn(Duration), who: c_int| {
        let before = usage(who);
        work(WORK);
        let after = usage(who);
        ((after.user - before.user).as_millis() as i64, (after.system - before.system).as_millis() as i64)
    };
    let (user, system) = share(compute, OWN);
    report
        .check(user >= 120 && system < user, format_args!("computing is time of the program: {user} and {system} ms"));
    let (user, system) = share(call, THREAD);
    report.check(
        system >= 40 && user + system >= 120,
        format_args!("calls are time of the kernel: {user} and {system} ms"),
    );
    let before = usage(OWN);
    spawn(|| compute(WORK)).join().expect("a thread");
    let used = usage(OWN).user - before.user;
    report.check(used >= WORK * 6 / 10, format_args!("the time of a thread that has ended stays: {used:.0?}"));
    let steps: Vec<_> = (0..2000).map(|_| usage(OWN)).collect();
    let is_steady = steps.windows(2).all(|pair| pair[0].user <= pair[1].user && pair[0].system <= pair[1].system);
    report.check(is_steady, "neither goes back");
}

fn check_counts(report: &mut Report) {
    const PAGES: usize = 1000;
    let before = usage(OWN);
    let memory = black_box(vec![1_u8; PAGES * 4096]);
    (0..20).for_each(|_| sleep(Duration::from_millis(1)));
    let after = usage(OWN);
    let faults = after.faults - before.faults;
    report.check(faults >= 1 && black_box(memory[77]) == 1, format_args!("new pages are faults: {faults}"));
    report.check(after.waits - before.waits >= 20, format_args!("20 sleeps are waits: {}", after.waits - before.waits));
    report.check(after.kib >= 4000, format_args!("at least 4 MB are in memory: {} KiB", after.kib));
    let before = usage(CHILDREN);
    let ended = in_child(|| {
        compute(Duration::from_millis(100));
        0
    });
    report.check_eq(ended.wait(), Ending::Exit(0), "a child computes");
    let used = usage(CHILDREN).user - before.user;
    report.check(used >= Duration::from_millis(60), format_args!("...which counts for its parent: {used:.0?}"));
    let before = usage(CHILDREN).user;
    let compute_shortly = || {
        compute(Duration::from_millis(3));
        0
    };
    let endings: Vec<_> = (0..20).map(|_| in_child(compute_shortly).wait()).collect();
    let used = usage(CHILDREN).user - before;
    let is_counted = endings.iter().all(|&ending| ending == Ending::Exit(0)) && used >= Duration::from_millis(30);
    report.check(is_counted, format_args!("...and so do 20 children that need 3 ms each: {used:.0?}"));
}

static TIMES: AtomicU32 = AtomicU32::new(0);
static IN_THREAD: AtomicU32 = AtomicU32::new(0);
static WORKER: AtomicI32 = AtomicI32::new(0);

extern "C" fn count(_: i32, _: *mut u8, _: *mut Context) {
    TIMES.fetch_add(1, Relaxed);
    // SAFETY: changes nothing.
    if unsafe { gettid() } == WORKER.load(Relaxed) {
        IN_THREAD.fetch_add(1, Relaxed);
    }
}

fn check_timer(report: &mut Report, which: c_int, signal: i32, name: &str) {
    const EVERY_10_MS: [c_long; 4] = [0, 10_000, 0, 10_000];
    on_signal(signal, count);
    let set = |times: &[c_long; 4]| {
        let mut before = [0; 4];
        // SAFETY: both are whole structures.
        assert_eq!(unsafe { setitimer(which, times, &raw mut before) }, 0);
        before
    };
    [&TIMES, &IN_THREAD].iter().for_each(|count| count.store(0, Relaxed));
    set(&EVERY_10_MS);
    sleep(Duration::from_millis(100));
    let asleep = TIMES.load(Relaxed);
    let before = usage(OWN);
    let worker = spawn(|| {
        // SAFETY: changes nothing.
        WORKER.store(unsafe { gettid() }, Relaxed);
        compute(Duration::from_millis(300));
    });
    worker.join().expect("a thread");
    let used = usage(OWN).user - before.user;
    let mut now = [0; 4];
    // SAFETY: the kernel writes one whole structure.
    assert_eq!(unsafe { getitimer(which, &raw mut now) }, 0);
    report.check_eq((now[0], now[1]), (0, 10_000), format_args!("{name} says its interval"));
    set(&[0; 4]);
    let (all, there) = (TIMES.load(Relaxed), IN_THREAD.load(Relaxed));
    report.check(asleep <= 2, format_args!("{name} rests while nobody computes: {asleep}"));
    let wanted = (used.as_millis() / 40) as u32..=(used.as_millis() * 3 / 20) as u32;
    report
        .check(all >= 5 && wanted.contains(&all), format_args!("...and comes every 10 ms of {used:.0?}: {all} times"));
    report.check(there * 10 >= all * 8, format_args!("...to the thread that computes: {there}"));
}

pub fn lxusage(_: &[String]) -> i32 {
    const PROGRAM_USED_TIME: i32 = 26;
    const USED_TIME: i32 = 27;
    let mut report = Report::new("LXUSAGE");
    check_times(&mut report);
    check_counts(&mut report);
    check_timer(&mut report, 1, PROGRAM_USED_TIME, "ITIMER_VIRTUAL");
    check_timer(&mut report, 2, USED_TIME, "ITIMER_PROF");
    report.finish()
}
