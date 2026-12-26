use std::cell::Cell;
use std::ffi::{c_int, c_void};
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Barrier, Condvar, Mutex};
use std::thread::{scope, sleep, yield_now};
use std::time::Duration;

use crate::linux::Ending::Exit;
use crate::linux::in_child;
use crate::report::Report;

thread_local! {
    static MINE: Cell<u64> = const { Cell::new(0) };
    static MORE: Cell<[u8; 256]> = const { Cell::new([0; 256]) };
}

pub fn lxthread(_: &[String]) -> i32 {
    const THREADS: usize = 4;
    const TIMES: usize = 2000;
    let mut report = Report::new("LXTHREAD");
    let (sum, arrived, all_there) = (Mutex::new(0), Mutex::new(0), Condvar::new());
    let ends = scope(|scope| {
        let threads: Vec<_> = (0..THREADS)
            .map(|number| {
                let (sum, arrived, all_there) = (&sum, &arrived, &all_there);
                scope.spawn(move || {
                    MINE.set(number as u64);
                    (0..TIMES).for_each(|_| *sum.lock().expect("the lock") += 1);
                    let mut count = arrived.lock().expect("the lock");
                    *count += 1;
                    all_there.notify_all();
                    drop(all_there.wait_while(count, |count| *count < THREADS));
                    (MINE.get() == number as u64).then_some(number + 100)
                })
            })
            .collect();
        threads.into_iter().map(|thread| thread.join().ok().flatten()).collect::<Vec<_>>()
    });
    report.check_eq(sum.into_inner().ok(), Some(THREADS * TIMES), "a lock keeps every step of four threads");
    let wanted: Vec<_> = (100..100 + THREADS).map(Some).collect();
    report.check_eq(ends, wanted, "threads wait for each other, keep their own storage and return a value");
    report.finish()
}

fn storage(report: &mut Report, threads: usize, rounds: usize, pause: impl Fn(usize) + Sync) {
    let (wrong, checks, stop) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicBool::new(false));
    let started = Barrier::new(threads);
    scope(|scope| {
        for number in 0..threads {
            let (wrong, checks, stop, started, pause) = (&wrong, &checks, &stop, &started, &pause);
            scope.spawn(move || {
                let mark = 0xA5A5 << 32 | number as u64;
                MINE.set(mark);
                MORE.set([number as u8; 256]);
                started.wait();
                for round in 0..rounds {
                    pause(round);
                    let is_right = MINE.get() == mark && black_box(MORE.get()) == [number as u8; 256];
                    wrong.fetch_add((!is_right).into(), Relaxed);
                    checks.fetch_add(1, Relaxed);
                    if stop.load(Relaxed) {
                        break;
                    }
                }
            });
        }
    });
    report.check_eq(checks.into_inner(), threads * rounds, format_args!("{threads} threads look {rounds} times"));
    report.check_eq(wrong.into_inner(), 0, "...and each finds its own storage");
}

pub fn lxtls(_: &[String]) -> i32 {
    let mut report = Report::new("LXTLS");
    storage(&mut report, 8, 200, |_| sleep(Duration::from_millis(1)));
    let child = std::thread::spawn(|| {
        MINE.set(0xDEAD_BEEF);
        in_child(|| i32::from(MINE.get() != 0xDEAD_BEEF)).wait()
    });
    report.check_eq(
        child.join().ok(),
        Some(Exit(0)),
        "a child forked by another thread keeps the storage of that thread",
    );
    report.finish()
}

pub fn lxtlsmany(_: &[String]) -> i32 {
    let mut report = Report::new("LXTLSMANY");
    MINE.set(0xCAFE);
    storage(
        &mut report,
        120,
        1000,
        |round| {
            if round % 8 == 0 { sleep(Duration::from_micros(200)) } else { yield_now() }
        },
    );
    report.check_eq(MINE.get(), 0xCAFE, "the first thread keeps its own, too");
    report.finish()
}

unsafe extern "C" {
    fn pthread_self() -> usize;
    fn pthread_getattr_np(thread: usize, attributes: *mut [u64; 7]) -> c_int;
    fn pthread_attr_getstack(attributes: *const [u64; 7], start: *mut *mut c_void, len: *mut usize) -> c_int;
    fn pthread_attr_destroy(attributes: *mut [u64; 7]) -> c_int;
}

/// A garbage collector scans the range that glibc reports, so it has to hold every local variable.
fn check_stack(report: &mut Report, who: &str, local: usize) {
    let (mut attributes, mut start, mut len) = ([0; 7], std::ptr::null_mut(), 0);
    // SAFETY: the structure has the 56 bytes of glibc, and is used only between these calls.
    let answers = unsafe {
        let made = pthread_getattr_np(pthread_self(), &mut attributes);
        let found = pthread_attr_getstack(&attributes, &mut start, &mut len);
        pthread_attr_destroy(&mut attributes);
        [made, found]
    };
    let is_inside = (start.addr()..start.addr() + len).contains(&local);
    report.check(answers == [0, 0] && is_inside, format_args!("the stack glibc reports for {who} holds its variables"));
}

pub fn lxstack(_: &[String]) -> i32 {
    let mut report = Report::new("LXSTACK");
    let local = 0;
    check_stack(&mut report, "the first thread", black_box(&raw const local).addr());
    let mut deep = [0_u8; 512 << 10];
    check_stack(&mut report, "a frame of 512 KiB", black_box(&raw mut deep).addr());
    scope(|scope| {
        scope.spawn(|| {
            let local = 0;
            check_stack(&mut report, "another thread", black_box(&raw const local).addr());
        });
    });
    report.finish()
}
