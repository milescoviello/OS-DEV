use core::sync::atomic::Ordering::Relaxed;
use core::sync::atomic::{AtomicI32, AtomicU32, AtomicU64};

use ulib::process::{end, wait_for};
use ulib::signal::{Details, Interrupted, handle, seen, watch};
use ulib::system::*;
use ulib::{files, sleep_ms, uptime_ms};

use super::descriptor_test::{is_ready, new_pipe, next};
use super::process_test::{Child, start, start_check, start_to_end_it, went_well};
use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("signalfd: two signals wait in a file", signals_wait),
    ("single steps: the trace has them", steps_are_traced),
    ("sigsuspend: it waits and puts the mask back", wait_restores_mask),
    ("pause: it waits for a signal", pause_waits),
    ("process group: a signal reaches all", group_gets_signal),
    ("process group: stop and continue", group_stops),
    ("kill: a program that only computes", computing_program_ends),
    ("kill: a program that waits for its child", waiting_program_ends),
    ("signals that nobody handles end the program", unhandled_signals_end),
    ("a child's end: signals to both sides", ends_are_signaled),
    ("sigprocmask: a blocked signal waits", blocked_signal_waits),
    ("sigaction: a handler with details", handler_gets_details),
    ("real-time signals: each one arrives, in order", each_signal_arrives),
    ("sigaltstack: a handler on a stack of its own", handler_has_own_stack),
];

const INTERRUPT: u32 = 2;
const USER_1: u32 = SIGUSR1;
const USER_2: u32 = 12;

fn signals_wait() -> Outcome {
    signals_as_file(1 << USER_1 | 1 << USER_2);
    raise(USER_1);
    raise(USER_2);
    let next = || files::read_start("/proc/self/sigfd", 15);
    let first = expect(next(), "first signal")?;
    let second = expect(next(), "second signal")?;
    check(first.starts_with(b"10") && second.starts_with(b"12"), "other signals arrived")
}

fn steps_are_traced() -> Outcome {
    const STEPS: i32 = 8;
    trace_steps(STEPS);
    let trace = expect(files::read_start("/proc/self/sstrace", 640), "trace")?;
    check(trace.split(|&byte| byte == b'\n').count() > STEPS as usize, "steps are missing")
}

fn wait_restores_mask() -> Outcome {
    let child = start_check(|| {
        watch(USER_1);
        change_blocked(SIG_BLOCK, 1 << USER_1);
        let has_failed = wait_for_signal(0).is_none();
        let blocked = change_blocked(SIG_BLOCK, 0);
        has_failed && seen(USER_1) == 1 && blocked.is_some_and(|signals| signals & 1 << USER_1 != 0)
    })?;
    sleep_ms(150);
    queue_signal(child, USER_1, 0);
    check(went_well(child), "it did not wait, or the signal is not blocked any more")
}

fn pause_waits() -> Outcome {
    let child = start_check(|| {
        watch(USER_1);
        let start = uptime_ms();
        pause();
        uptime_ms() - start >= 150 && seen(USER_1) == 1
    })?;
    sleep_ms(200);
    queue_signal(child, USER_1, 0);
    check(went_well(child), "it did not wait for the signal")
}

fn group_gets_signal() -> Outcome {
    let member = || {
        start_check(|| {
            watch(INTERRUPT);
            (0..200).any(|_| {
                sleep_ms(20);
                seen(INTERRUPT) > 0
            })
        })
    };
    let (leader, other) = (member()?, member()?);
    set_group(leader, leader);
    set_group(other, leader);
    sleep_ms(200);
    check(signal_group(leader, INTERRUPT) == Some(2), "it did not reach two processes")?;
    check(went_well(leader) & went_well(other), "a member did not get it")
}

fn group_stops() -> Outcome {
    let segment = expect(memory_segment(IPC_PRIVATE as i32, 4096, IPC_CREAT), "segment")? as i32;
    let counter = expect(ulib::memory::Mapping::segment(segment, 4096), "view")?;
    let count = counter.word();
    remove_memory_segment(segment, IPC_RMID);
    let Child { process: child, task } = start_to_end_it(|| {
        loop {
            count.fetch_add(1, Relaxed);
            let_others_run();
        }
    })?;
    let count_after = |ms| {
        sleep_ms(ms);
        count.load(Relaxed)
    };
    set_group(child, child);
    check(count_after(100) > 0, "the child does not run")?;
    for _ in 0..10 {
        signal_group(child, SIGTSTP);
        let stopped_at = count_after(30);
        check(count_after(30) == stopped_at, "the child runs on")?;
        signal_group(child, SIGCONT);
        check(count_after(40) != stopped_at, "the child does not go on")?;
    }
    signal_group(child, SIGTSTP);
    sleep_ms(30);
    let process = expect(open_process(child), "process file")? as i32;
    end(task);
    check(is_ready(process, POLLIN, 2000), "a stopped process does not end")
}

fn waiting_program_ends() -> Outcome {
    const CHILD_SLEEPS_MS: u32 = 2000;
    let waiting = start_to_end_it(|| {
        let child = start(|| {
            sleep_ms(CHILD_SLEEPS_MS);
            0
        });
        child.ok().and_then(wait_for).unwrap_or(1)
    })?;
    let process = expect(open_process(waiting.process), "process file")? as i32;
    sleep_ms(100);
    end(waiting.task);
    check(is_ready(process, POLLIN, 500), "it goes on until its child ends")
}

fn unhandled_signals_end() -> Outcome {
    const ENDED_BY: i32 = 128;
    const KILL: u32 = 9;
    const BROKEN_PIPE: i32 = 13;
    const ALARM: i32 = 14;
    const TERMINATE: u32 = 15;
    let sleep = || {
        sleep_ms(3000);
        0
    };
    let ends_by = |child: u32, signal: i32| wait_for(child) == Some(ENDED_BY + signal);

    let waiting = start(|| {
        alarm(50);
        sleep()
    })?;
    check(ends_by(waiting, ALARM), "an alarm does not end a program that waits")?;
    let computing = start(|| {
        alarm(50);
        let start = uptime_ms();
        while uptime_ms() - start < 3000 {}
        0
    })?;
    check(ends_by(computing, ALARM), "an alarm does not end a program that computes")?;
    let member = start(sleep)?;
    set_group(member, member);
    signal_group(member, TERMINATE);
    check(ends_by(member, TERMINATE as i32), "a signal to the group does not end a member")?;
    let watched = start(sleep)?;
    let process = expect(open_process(watched), "process file")? as i32;
    signal_process(process, KILL);
    check(ends_by(watched, KILL as i32), "a signal through the process file does not end it")?;
    let writing = start(|| {
        let Ok([reader, writer]) = new_pipe() else { return 0 };
        close(reader);
        write(writer, b"x");
        0
    })?;
    check(ends_by(writing, BROKEN_PIPE), "a write that nobody can read does not end the program")
}

fn computing_program_ends() -> Outcome {
    let child = start_to_end_it(|| {
        loop {
            core::hint::spin_loop();
        }
    })?;
    let process = expect(open_process(child.process), "process file")? as i32;
    sleep_ms(50);
    end(child.task);
    check(is_ready(process, POLLIN, 2000), "it does not end")
}

fn ends_are_signaled() -> Outcome {
    let [output, input] = new_pipe()?;
    watch(SIGCHLD);
    let parent = start_check(|| {
        start_check(|| {
            watch(USER_1);
            control_process(PR_SET_PDEATHSIG, USER_1.into());
            let is_seen = (0..100).any(|_| {
                sleep_ms(20);
                seen(USER_1) > 0
            });
            write(input, if is_seen { b"y" } else { b"n" }).is_some()
        })
        .is_ok_and(|_| {
            sleep_ms(100);
            true
        })
    })?;
    check(went_well(parent), "the child failed")?;
    check(seen(SIGCHLD) > 0, "the parent got no signal")?;
    check(next(output).as_deref() == Some(b"y"), "the grandchild got no signal")
}

fn blocked_signal_waits() -> Outcome {
    watch(USER_1);
    change_blocked(SIG_BLOCK, 1 << USER_1);
    raise(USER_1);
    sleep_ms(60);
    check(seen(USER_1) == 0, "it arrived although it is blocked")?;
    check(waiting_signals().is_some_and(|signals| signals & 1 << USER_1 != 0), "it does not wait")?;
    change_blocked(SIG_UNBLOCK, 1 << USER_1);
    sleep_ms(60);
    check(seen(USER_1) == 1, "it did not arrive afterwards")
}

fn handler_gets_details() -> Outcome {
    static SIGNAL: AtomicI32 = AtomicI32::new(0);
    static PLACE: AtomicU64 = AtomicU64::new(0);
    extern "C" fn note(_: i32, details: &Details, interrupted: &Interrupted) {
        SIGNAL.store(details.signal, Relaxed);
        PLACE.store(interrupted.instruction, Relaxed);
    }
    check(handle(USER_1, false, note), "it was refused")?;
    raise(USER_1);
    check(SIGNAL.load(Relaxed) == USER_1 as i32, "another signal")?;
    check(PLACE.load(Relaxed) != 0, "it does not know the interrupted place")
}

fn each_signal_arrives() -> Outcome {
    const VALUES: [u64; 3] = [0xAA11, 0xBB22, 0xCC33];
    static COUNT: AtomicU32 = AtomicU32::new(0);
    static SEEN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
    extern "C" fn note(_: i32, details: &Details, _: &Interrupted) {
        let place = COUNT.fetch_add(1, Relaxed) as usize;
        if let Some(seen) = SEEN.get(place).filter(|_| details.origin == SI_QUEUE) {
            seen.store(details.value, Relaxed);
        }
    }
    handle(SIGRTMIN, false, note);
    for value in VALUES {
        queue_signal(0, SIGRTMIN, value);
    }
    sleep_ms(50);
    check(COUNT.load(Relaxed) == 3, "another number arrived")?;
    check(SEEN.each_ref().map(|seen| seen.load(Relaxed)) == VALUES, "they came in another order")
}

fn handler_has_own_stack() -> Outcome {
    const LEN: usize = 8192;
    static PLACE: AtomicU64 = AtomicU64::new(0);
    extern "C" fn note(_: i32, _: &Details, _: &Interrupted) {
        let on_stack = 0_u8;
        PLACE.store((&raw const on_stack).addr() as u64, Relaxed);
    }
    let stack = alloc::vec![0; LEN].leak();
    let start = stack.as_ptr().addr() as u64;
    check(signal_stack(stack).is_some() && handle(SIGRTMIN, true, note), "it was refused")?;
    raise(SIGRTMIN);
    check((start..start + LEN as u64).contains(&PLACE.load(Relaxed)), "it ran on another stack")
}
