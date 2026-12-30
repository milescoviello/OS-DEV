use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use std::thread::scope;

use super::waiting::soon;
use crate::linux::EINVAL;
use crate::report::Report;
use crate::signals::*;
use crate::waits::{signal_thread, thread_id};

pub fn lxsig(_: &[String]) -> i32 {
    const LAST: i32 = 64;
    let mut report = Report::new("LXSIG");
    count_signal(USR1);
    raise(USR1);
    report.check_eq(taken(USR1), 1, "a handler runs");
    report.check_eq(handler_of(USR1), count as *const () as usize, "sigaction reports it");
    set_action(USR2, IGNORE, 0, 0).expect("sigaction");
    raise(USR2);
    report.check(!is_in(pending(), USR2), "an ignored signal does not wait");
    report.check_eq(handler_of(USR2), IGNORE, "sigaction reports SIG_IGN");
    count_signal(WINCH);
    block(WINCH, true);
    raise(WINCH);
    report.check_eq((taken(WINCH), is_in(pending(), WINCH)), (0, true), "a blocked signal waits");
    block(WINCH, false);
    report.check_eq((taken(WINCH), is_in(blocked(), WINCH)), (1, false), "...and arrives once it is let in");
    block(LAST, true);
    raise(LAST);
    report.check_eq((is_in(blocked(), LAST), is_in(pending(), LAST)), (true, true), "...and so does the last one, 64");
    set_action(LAST, IGNORE, 0, 0).expect("sigaction");
    block(LAST, false);
    report.check_eq(set_action(KILL, count as *const () as usize, 0, 0), Err(EINVAL), "SIGKILL takes no handler");
    report.finish()
}

pub fn lxtsig(_: &[String]) -> i32 {
    const THREADS: usize = 4;
    let mut report = Report::new("LXTSIG");
    count_signal(USR1);
    count_signal(USR2);
    let threads = [const { AtomicI32::new(0) }; THREADS];
    let (started, stop) = (Barrier::new(THREADS + 1), AtomicBool::new(false));
    scope(|scope| {
        let workers = threads.each_ref().map(|id| {
            scope.spawn(|| {
                id.store(thread_id(), SeqCst);
                started.wait();
                soon(|| stop.load(SeqCst));
            })
        });
        started.wait();
        let threads = threads.each_ref().map(|id| id.load(SeqCst));
        for (number, id) in threads.into_iter().enumerate() {
            signal_thread(id, USR1).expect("tgkill");
            let has_arrived = soon(|| taken(USR1) as usize > number);
            report.check_eq(
                (has_arrived, thread_of_last()),
                (true, id),
                "a signal runs its handler on the thread it names",
            );
        }
        signal_thread(thread_id(), USR1).expect("tgkill");
        report.check_eq(thread_of_last(), thread_id(), "...also on the calling one");
        block(USR2, true);
        signal_thread(threads[0], USR2).expect("tgkill");
        let has_arrived = soon(|| taken(USR2) == 1);
        block(USR2, false);
        report.check_eq(
            (has_arrived, thread_of_last()),
            (true, threads[0]),
            "a signal blocked in one thread reaches another",
        );
        count_signal(USR1);
        threads.iter().for_each(|&id| assert_eq!(signal_thread(id, USR1), Ok(0), "tgkill"));
        report.check(soon(|| taken(USR1) as usize == THREADS), "threads take their signals at once");
        stop.store(true, SeqCst);
        let ends = workers.into_iter().map(|worker| worker.join().is_ok()).filter(|&ends| ends).count();
        report.check_eq(ends, THREADS, "every thread goes on after its handler");
    });
    report.finish()
}
