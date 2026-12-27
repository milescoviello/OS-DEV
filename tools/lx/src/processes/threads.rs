use std::arch::asm;
use std::cell::Cell;
use std::ffi::{c_int, c_void};
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Barrier, Condvar, Mutex};
use std::thread::{scope, sleep, yield_now};
use std::time::Duration;

use crate::linux::Ending::Exit;
use crate::linux::{EPERM, in_child, leave, result};
use crate::report::Report;
use crate::waits::syscall;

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
    check_end_of_first(&mut report);
    report.finish()
}

fn check_end_of_first(report: &mut Report) {
    const EXIT: i64 = 60;
    const LATER: Duration = Duration::from_millis(100);
    // SAFETY: only this thread ends, and it uses nothing that the other one borrows.
    let end_first = |code: i32| unsafe { syscall(EXIT, code) };
    let child = in_child(|| {
        std::thread::spawn(|| {
            sleep(LATER);
            leave(7)
        });
        end_first(3);
        1
    });
    report.check_eq(child.wait(), Exit(7), "the first thread can end, and another one goes on and ends the program");
    let child = in_child(|| {
        std::thread::spawn(|| sleep(LATER));
        end_first(3);
        1
    });
    report.check_eq(child.wait(), Exit(0), "after the last thread the program ends with the code of that one");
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

fn second_register() -> u64 {
    let first: u64;
    // SAFETY: the caller points the register at a number.
    unsafe { asm!("mov {}, gs:[0]", out(reg) first, options(readonly, nostack, preserves_flags)) };
    first
}

/// Firefox reads the memory of its sandboxed libraries through GS.
fn check_second_register(report: &mut Report) {
    const CALL: i64 = 158;
    const SET_GS: u64 = 0x1001;
    const SET_FS: u64 = 0x1002;
    const GET_GS: u64 = 0x1004;
    // SAFETY: this only changes GS, which nothing else here uses, and addresses that Linux refuses.
    let ask = |command: u64, address: u64| result(unsafe { syscall(CALL, command, address) } as i32);
    let wrong = AtomicUsize::new(0);
    scope(|scope| {
        for number in 1..=8_u64 {
            let wrong = &wrong;
            scope.spawn(move || {
                let own = black_box(number);
                let is_set = ask(SET_GS, (&raw const own).addr() as u64).is_ok();
                let is_kept = is_set
                    && (0..500).all(|_| {
                        yield_now();
                        second_register() == number
                    });
                wrong.fetch_add((!is_kept).into(), Relaxed);
                ask(SET_GS, 0).expect("arch_prctl");
            });
        }
    });
    report.check_eq(wrong.into_inner(), 0, "each of eight threads keeps its own GS");
    let own = 77_u64;
    let address = (&raw const own).addr() as u64;
    ask(SET_GS, address).expect("arch_prctl");
    let mut answer = 0_u64;
    ask(GET_GS, (&raw mut answer).addr() as u64).expect("arch_prctl");
    report.check_eq(answer, address, "GS can be read back");
    report.check_eq(in_child(|| i32::from(second_register() != 77)).wait(), Exit(0), "a forked child has it, too");
    ask(SET_GS, 0).expect("arch_prctl");
    for (command, name) in [(SET_FS, "FS"), (SET_GS, "GS")] {
        report.check_eq(
            ask(command, 1 << 63).err(),
            Some(EPERM),
            format_args!("{name} takes no address of the kernel"),
        );
    }
}

pub fn lxtls(_: &[String]) -> i32 {
    let mut report = Report::new("LXTLS");
    check_second_register(&mut report);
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
