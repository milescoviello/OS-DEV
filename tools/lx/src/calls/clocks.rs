use std::hint::black_box;
use std::thread::{scope, sleep};
use std::time::{Duration, Instant};

use crate::linux::{EINVAL, result};
use crate::report::Report;
use crate::waits::{Time, clock_gettime, syscall};

const REAL_TIME: i32 = 0;
const OF_PROCESS: i32 = 2;
const OF_THREAD: i32 = 3;
const COARSE_REAL_TIME: i32 = 5;

unsafe extern "C" {
    fn sched_setaffinity(id: i32, len: usize, mask: *const u64) -> i32;
    fn sched_getaffinity(id: i32, len: usize, mask: *mut u64) -> i32;
}

fn read(clock: i32) -> Result<Duration, i32> {
    let mut time = Time::default();
    // SAFETY: the kernel writes one time.
    result(unsafe { clock_gettime(clock, &mut time) })?;
    Ok(time.into())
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

pub fn check(report: &mut Report) {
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
