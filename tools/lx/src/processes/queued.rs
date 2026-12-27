use std::ffi::c_int;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::thread::{sleep, spawn};
use std::time::Duration;

use crate::linux::Ending::{Exit, Signal};
use crate::linux::*;
use crate::report::Report;
use crate::signals::*;
use crate::waits::{raw_call, thread_id};

const TERM: i32 = 15;
const CHILD: i32 = 17;
const QUEUED: i32 = 40;

const WAIT: i64 = 128;
const SEND: i64 = 129;
const TIMER_CREATE: i64 = 222;
const TIMER_SET: i64 = 223;
const TIMER_GET: i64 = 224;
const TIMER_DELETE: i64 = 226;

const SHORT: Duration = Duration::from_millis(30);

type Info = [i32; 32];

fn wait_for(signals: u64, longest: Duration) -> Result<(i32, Info), i32> {
    let (mut info, time) = ([0; 32], [longest.as_secs(), longest.subsec_nanos().into()]);
    let places = [(&raw const signals).addr(), (&raw mut info).addr(), (&raw const time).addr(), 8];
    raw_call(WAIT, places).map(|signal| (signal, info))
}

fn check_held_back(report: &mut Report) {
    let child = in_child(|| {
        block(TERM, true);
        raise(TERM);
        sleep(SHORT);
        wait_for(bit(TERM), SHORT).map_or(1, |(signal, _)| signal)
    });
    report.check_eq(child.wait(), Exit(TERM), "a blocked signal waits, and sigtimedwait takes it");
    let child = in_child(|| {
        block(TERM, true);
        raise(TERM);
        block(TERM, false);
        1
    });
    report.check_eq(child.wait(), Signal(TERM), "...or does what it does when it is let in");
    let child = in_child(|| {
        raise(USR1);
        1
    });
    report.check_eq(child.wait(), Signal(USR1), "SIGUSR1 ends a program that does not know it");
    block(USR2, true);
    report.check_eq(
        wait_for(bit(USR2), SHORT).map(|(signal, _)| signal),
        Err(EAGAIN),
        "without a signal time runs out",
    );
    let own = std::process::id() as i32;
    let sender = spawn(move || {
        sleep(SHORT);
        Child(own).signal(USR2)
    });
    let found = wait_for(bit(USR2), Duration::from_secs(5)).map(|(signal, _)| signal);
    report.check_eq((found, sender.join().ok()), (Ok(USR2), Some(Ok(0))), "a signal wakes the one that waits for it");
    block(USR2, false);
}

fn check_values(report: &mut Report) {
    block(QUEUED, true);
    let own = std::process::id() as usize;
    let send = |value: i32| {
        let mut info: Info = [0; 32];
        (info[0], info[2], info[4], info[6]) = (QUEUED, -1, own as i32, value);
        raw_call(SEND, [own, QUEUED as usize, (&raw const info).addr(), 0])
    };
    report.check_eq([send(7), send(8)], [Ok(0); 2], "a signal can carry a value");
    let take = || wait_for(bit(QUEUED), SHORT).map(|(_, info)| (info[2], info[4], info[6]));
    let wanted = [7, 8].map(|value| Ok((-1, own as i32, value)));
    report.check_eq([take(), take()], wanted, "...and each one is kept, with its sender");
    report.check_eq(take(), Err(EAGAIN), "...once");
}

fn check_child(report: &mut Report) {
    block(CHILD, true);
    let child = in_child(|| 3);
    let found = wait_for(bit(CHILD), Duration::from_secs(5)).map(|(signal, info)| (signal, info[4]));
    report.check_eq(found, Ok((CHILD, child.id())), "a child that ends tells who it is");
    report.check_eq(child.wait(), Exit(3), "...and can still be waited for");
    block(CHILD, false);
}

static TIMES: AtomicU32 = AtomicU32::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);

extern "C" fn count(_: c_int, _: *mut u8, _: *mut Context) {
    TIMES.fetch_add(1, SeqCst);
    THREAD.store(thread_id() as u32, SeqCst);
}

fn timer(how: i32, thread: i32) -> Result<i32, i32> {
    const MONOTONIC: usize = 1;
    let mut wish = [0_i32; 16];
    (wish[2], wish[3], wish[4]) = (USR1, how, thread);
    let mut id = -1;
    raw_call(TIMER_CREATE, [MONOTONIC, (&raw const wish).addr(), (&raw mut id).addr(), 0]).map(|_| id)
}

fn set_timer(id: i32, every: Duration) -> Result<i32, i32> {
    let ns = u64::from(every.subsec_nanos());
    let times = [0, ns, 0, ns];
    raw_call(TIMER_SET, [id as usize, 0, (&raw const times).addr(), 0])
}

fn check_timers(report: &mut Report) {
    const FOR_PROCESS: i32 = 0;
    const FOR_THREAD: i32 = 4;
    on_signal(USR1, count);
    let id = timer(FOR_PROCESS, 0).expect("timer_create");
    set_timer(id, Duration::from_millis(20)).expect("timer_settime");
    let mut times = [0_u64; 4];
    raw_call(TIMER_GET, [id as usize, (&raw mut times).addr(), 0, 0]).expect("timer_gettime");
    // SAFETY: the kernel has written them.
    let times = unsafe { (&raw const times).read_volatile() };
    report.check(times[1] == 20_000_000 && (1..=20_000_000).contains(&times[3]), "a timer tells how long it has left");
    while TIMES.load(SeqCst) < 3 {
        sleep(Duration::from_millis(5));
    }
    report.check_eq(raw_call(TIMER_DELETE, [id as usize, 0, 0, 0]), Ok(0), "it comes back until it is deleted");
    let before = TIMES.load(SeqCst);
    sleep(Duration::from_millis(60));
    report.check_eq(TIMES.load(SeqCst), before, "...and then no more");
    let of_thread = spawn(|| {
        let id = timer(FOR_THREAD, thread_id()).expect("timer_create");
        set_timer(id, Duration::from_millis(10)).expect("timer_settime");
        let before = TIMES.load(SeqCst);
        while TIMES.load(SeqCst) == before {
            sleep(Duration::from_millis(5));
        }
        raw_call(TIMER_DELETE, [id as usize, 0, 0, 0]).expect("timer_delete");
        THREAD.load(SeqCst) == thread_id() as u32
    });
    report.check_eq(of_thread.join().ok(), Some(true), "a timer can be for one thread");
    report.check_eq(raw_call(TIMER_DELETE, [99, 0, 0, 0]), Err(EINVAL), "a timer that is not there is refused");
}

pub fn lxqueued(_: &[String]) -> i32 {
    let mut report = Report::new("LXQUEUED");
    check_held_back(&mut report);
    check_values(&mut report);
    check_child(&mut report);
    check_timers(&mut report);
    report.finish()
}
