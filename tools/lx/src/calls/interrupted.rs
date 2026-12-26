use std::io::pipe;
use std::os::fd::AsRawFd;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::linux::*;
use crate::report::Report;
use crate::signals::*;
use crate::waits::*;

const MISSING: i32 = 999_999;

unsafe extern "C" {
    fn alarm(seconds: u32) -> u32;
    fn getppid() -> i32;
    fn setitimer(which: i32, new: *const [i64; 4], old: *mut [i64; 4]) -> i32;
    fn getitimer(which: i32, now: *mut [i64; 4]) -> i32;
}

fn check_missing(report: &mut Report) {
    let own = std::process::id() as i32;
    let found = [Child(own).signal(0), signal_thread(thread_id(), 0)];
    report.check_eq(found, [Ok(0); 2], "signal 0 finds this process and thread");
    let missing = [Child(MISSING).signal(0), signal_any_thread(MISSING, 0), signal_any_thread(MISSING, USR1)];
    report.check_eq(missing, [Err(ESRCH); 3], "a signal finds no missing process or thread");
    report.check_eq(taken(USR1), 0, "...and reaches nobody else");
}

fn send_later(signal: i32) -> Child {
    in_child(|| {
        sleep(Duration::from_millis(100));
        // SAFETY: always sound.
        i32::from(Child(unsafe { getppid() }).signal(signal).is_err())
    })
}

fn check_waits(report: &mut Report) {
    const LONG_MS: i32 = 5000;
    let (quiet, _writer) = pipe().expect("a pipe");
    let quiet = quiet.as_raw_fd();
    let mut wanted = [Wanted { file: quiet, wanted: POLL_IN as i16, found: 0 }];
    let watch = Watch::new().expect("epoll_create1");
    watch.add(quiet, POLL_IN, 0).expect("epoll_ctl");
    let start = Instant::now();
    let child = send_later(USR2);
    let answer = poll(&mut wanted, Some(LONG_MS));
    let is_soon = start.elapsed() < Duration::from_secs(2);
    child.wait();
    report.check_eq((answer, taken(USR2), is_soon), (Err(EINTR), 1, true), "a signal ends poll");
    let child = send_later(USR2);
    let answer = watch.try_wait(Some(LONG_MS), None);
    child.wait();
    report.check_eq((answer, taken(USR2)), (Err(EINTR), 2), "a signal ends epoll_wait");
    block(USR1, true);
    raise(USR1);
    report.check_eq((poll(&mut wanted, Some(50)), taken(USR1)), (Ok(0), 0), "a blocked signal does not end poll");
    let answer = poll_with_mask(&mut wanted, Duration::from_secs(5), 0);
    report.check_eq((answer, taken(USR1)), (Err(EINTR), 1), "ppoll lets a signal in with its mask");
    raise(USR1);
    let answer = watch.try_wait(Some(LONG_MS), Some(0));
    report.check_eq((answer, taken(USR1)), (Err(EINTR), 2), "epoll_pwait lets a signal in with its mask");
    report.check_eq(poll_with_mask(&mut wanted, Duration::ZERO, 0), Ok(0), "ppoll still ends by its time");
    report.check(is_in(blocked(), USR1), "the mask is back after each of them");
    block(USR1, false);
}

fn check_alarms(report: &mut Report) {
    count_signal(ALARM);
    let start = Instant::now();
    // SAFETY: always sound.
    let left = unsafe { [alarm(9), alarm(1)] };
    report.check_eq(left, [0, 9], "alarm says what was left");
    let rest = sleep_once(Duration::from_secs(5));
    let spent = start.elapsed().as_millis();
    let is_right = rest.is_some_and(|rest| (2..=4).contains(&rest.as_secs())) && (900..3000).contains(&spent);
    report.check(is_right && taken(ALARM) == 1, "an alarm ends a sleep, which says what was left");
    const EVERY: [i64; 4] = [0, 100_000, 0, 200_000];
    let mut now = [0; 4];
    let start = Instant::now();
    // SAFETY: the kernel reads one structure and writes the other.
    let answers = unsafe { [setitimer(0, &EVERY, std::ptr::null_mut()), getitimer(0, &mut now)] };
    let is_right = now[..3] == EVERY[..3] && (1..=210_000).contains(&now[3]);
    report.check(answers == [0, 0] && is_right, "an interval timer starts and reads back");
    soon_exactly(|| taken(ALARM) >= 5);
    report.check(start.elapsed() >= Duration::from_millis(450), "it comes back every 100 ms");
    // SAFETY: as above.
    unsafe { [setitimer(0, &[0; 4], std::ptr::null_mut()), getitimer(0, &mut now)] };
    report.check_eq(now, [0; 4], "it stops");
}

/// Without sleeping, which the alarms would cut short.
fn soon_exactly(is_done: impl Fn() -> bool) {
    let start = Instant::now();
    while !is_done() && start.elapsed() < Duration::from_secs(5) {
        std::thread::yield_now();
    }
}

pub fn check(report: &mut Report) {
    count_signal(USR1);
    count_signal(USR2);
    check_missing(report);
    check_waits(report);
    check_alarms(report);
}
