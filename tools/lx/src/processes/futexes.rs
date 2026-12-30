use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::thread::{scope, sleep};
use std::time::Duration;

use super::waiting::soon;
use crate::linux::*;
use crate::memory::PAGE;
use crate::report::Report;
use crate::waits::*;

const TIME_TO_WAIT: Duration = Duration::from_millis(100);

fn place(word: &AtomicU32) -> usize {
    word.as_ptr().addr()
}

fn check_bits(report: &mut Report) {
    let (word, woken) = (AtomicU32::new(0), AtomicU32::new(0));
    let of_other_bits = scope(|scope| {
        for bits in [1, 2] {
            let (word, woken) = (&word, &woken);
            scope.spawn(move || {
                futex_wait_bits(place(word), 0, bits).ok();
                woken.fetch_or(bits, SeqCst);
            });
        }
        sleep(TIME_TO_WAIT);
        let none = futex_wake_bits(place(&word), 9, 4);
        let one = futex_wake_bits(place(&word), 9, 2);
        soon(|| woken.load(SeqCst) == 2);
        sleep(TIME_TO_WAIT);
        let after_one = woken.load(SeqCst);
        (none, one, after_one, futex_wake(place(&word), 9))
    });
    report.check_eq(of_other_bits, (Ok(0), Ok(1), 2, Ok(1)), "a wake with bits reaches who waits with one of them");
    report.check_eq(futex_wait_bits(place(&word), 0, 0), Err(EINVAL), "no bits at all are refused");
}

fn check_moves(report: &mut Report) {
    const REQUEUE_IF: i32 = 4;
    const WAITERS: u32 = 5;
    let (first, second, woken) = (AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0));
    let places = [place(&first), place(&second)];
    let counts = scope(|scope| {
        for _ in 0..WAITERS {
            scope.spawn(|| {
                futex_wait(places[0], 0, None).ok();
                woken.fetch_add(1, SeqCst);
            });
        }
        sleep(TIME_TO_WAIT);
        let refused = futex_of_two(places, REQUEUE_IF, [1, 9], 7);
        let moved = futex_of_two(places, REQUEUE_IF, [1, 9], 0);
        soon(|| woken.load(SeqCst) == 1);
        sleep(TIME_TO_WAIT);
        let after_move = woken.load(SeqCst);
        [refused, moved, Ok(after_move as i32), futex_wake(places[0], 9), futex_wake(places[1], 9)]
    });
    let expected = [Err(EAGAIN), Ok(5), Ok(1), Ok(0), Ok(4)];
    report.check_eq(counts, expected, "waiters move to another word, except for one that is woken");
}

fn check_changes(report: &mut Report) {
    const CHANGE_AND_WAKE: i32 = 5;
    const IS_EQUAL: u32 = 0;
    const IS_GREATER: u32 = 4;
    let code = |operation: u32, given: u32, comparison: u32, limit: u32| {
        operation << 28 | comparison << 24 | (given & 0xFFF) << 12 | limit & 0xFFF
    };
    let (first, second) = (AtomicU32::new(0), AtomicU32::new(0));
    let places = [place(&first), place(&second)];
    let results = [
        (code(0, 9, IS_EQUAL, 1), 9),
        (code(1, 5, IS_EQUAL, 1), 11),
        (code(1, 0xFFF, IS_EQUAL, 1), 5),
        (code(2, 8, IS_EQUAL, 1), 14),
        (code(3, 2, IS_EQUAL, 1), 4),
        (code(4, 7, IS_EQUAL, 1), 1),
        (code(8 | 2, 5, IS_EQUAL, 1), 38),
    ]
    .map(|(code, expected)| {
        second.store(6, SeqCst);
        let answer = futex_of_two(places, CHANGE_AND_WAKE, [1, 1], code);
        answer == Ok(0) && second.load(SeqCst) == expected
    });
    report.check_eq(results, [true; 7], "FUTEX_WAKE_OP changes the second word in each of its ways");
    second.store(0, SeqCst);
    let woken = scope(|scope| {
        scope.spawn(|| futex_wait(places[0], 0, None));
        scope.spawn(|| futex_wait(places[1], 0, None));
        sleep(TIME_TO_WAIT);
        let first_only = futex_of_two(places, CHANGE_AND_WAKE, [9, 9], code(0, 1, IS_GREATER, 0));
        let second_too = futex_of_two(places, CHANGE_AND_WAKE, [9, 9], code(0, 1, IS_GREATER, 0));
        [first_only, second_too]
    });
    report.check_eq(woken, [Ok(1), Ok(1)], "...and wakes who waits for it if it was as asked");
    let read_only = Map::anonymous(PAGE);
    read_only.protect(0, PAGE, 1).expect("mprotect");
    let refused = futex_of_two([places[0], read_only.address()], CHANGE_AND_WAKE, [1, 1], code(0, 1, IS_EQUAL, 0));
    report.check_eq(refused, Err(EFAULT), "...but not in memory that is read-only");
    const ADDS: u32 = 20_000;
    second.store(0, SeqCst);
    scope(|scope| {
        scope.spawn(|| {
            for _ in 0..ADDS {
                futex_of_two(places, CHANGE_AND_WAKE, [0, 0], code(1, 1, IS_EQUAL, 1)).ok();
            }
        });
        (0..ADDS).for_each(|_| _ = second.fetch_add(1, SeqCst));
    });
    report.check_eq(second.load(SeqCst), 2 * ADDS, "...as one step for the other threads");
}

fn check_many(report: &mut Report) {
    let words: [AtomicU32; 3] = Default::default();
    let all = words.each_ref().map(|word| (place(word), 0));
    let woken = scope(|scope| {
        let waiter = scope.spawn(|| futex_wait_any(&all, None));
        sleep(TIME_TO_WAIT);
        let count = futex_wake(all[2].0, 9);
        (count, waiter.join().ok(), futex_wake(all[0].0, 9))
    });
    report.check_eq(woken, (Ok(1), Some(Ok(2)), Ok(0)), "futex_waitv waits for several words and says which was woken");
    words[1].store(1, SeqCst);
    report.check_eq(futex_wait_any(&all, None), Err(EAGAIN), "...not if one of them has changed");
    let late = futex_wait_any(&all[..1], Some(now(MONOTONIC) + TIME_TO_WAIT));
    report.check_eq(late, Err(ETIMEDOUT), "...and not after its deadline");
    report.check_eq(futex_wait_any(&[], None), Err(EINVAL), "...and not for none at all");
}

fn check_owned(report: &mut Report) {
    const EDEADLK: i32 = 35;
    const THREADS: u32 = 4;
    const ROUNDS: u32 = 5000;
    let word = AtomicU32::new(0);
    let lock = place(&word);
    let own = || thread_id().cast_unsigned();
    let first = (futex_lock(lock, None), word.load(SeqCst) == own(), futex_lock(lock, None));
    report.check_eq(first, (Ok(0), true, Err(EDEADLK)), "a lock knows its owner, who cannot take it twice");
    let others = scope(|scope| {
        let late = || futex_lock(lock, Some(now(REAL_TIME) + TIME_TO_WAIT));
        scope.spawn(move || (futex_try_lock(lock), futex_unlock(lock), late())).join().ok()
    });
    report.check_eq(others, Some((Err(EAGAIN), Err(EPERM), Err(ETIMEDOUT))), "...nor can another thread, or free it");
    report.check_eq((futex_unlock(lock), word.load(SeqCst)), (Ok(0), 0), "...until the owner does");
    let mut count = 0;
    let shared = (&raw mut count).expose_provenance();
    scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                for _ in 0..ROUNDS {
                    if word.compare_exchange(0, own(), SeqCst, SeqCst).is_err() {
                        futex_lock(lock, None).expect("the lock");
                    }
                    let count = std::ptr::with_exposed_provenance_mut::<u32>(shared);
                    // SAFETY: only the owner of the lock gets here, and the scope ends before `count` does.
                    unsafe { count.write_volatile(count.read_volatile() + 1) };
                    if word.compare_exchange(own(), 0, SeqCst, SeqCst).is_err() {
                        futex_unlock(lock).expect("its own lock");
                    }
                }
            });
        }
    });
    report.check_eq((count, word.load(SeqCst)), (THREADS * ROUNDS, 0), "four threads take turns with it");
}

pub fn lxfutex(_: &[String]) -> i32 {
    let mut report = Report::new("LXFUTEX");
    let map = Map::anonymous(PAGE);
    let place = map.address();
    for (forks, what) in ["a wake reaches a waiting thread", "...also after a fork moved its page", "...and after two"]
        .into_iter()
        .enumerate()
    {
        let state = AtomicU32::new(0);
        scope(|scope| {
            scope.spawn(|| {
                state.store(1, SeqCst);
                futex_wait(place, 0, None).ok();
                state.store(2, SeqCst);
            });
            soon(|| state.load(SeqCst) == 1);
            sleep(Duration::from_millis(100));
            for _ in 0..forks {
                in_child(|| 0).wait();
                map.set(4, 0x5AFE_u32);
            }
            let woken = futex_wake(place, 1);
            report.check(soon(|| state.load(SeqCst) == 2) && woken == Ok(1), what);
            futex_wake(place, 1).ok();
        });
    }
    check_bits(&mut report);
    check_moves(&mut report);
    check_changes(&mut report);
    check_many(&mut report);
    check_owned(&mut report);
    report.finish()
}
