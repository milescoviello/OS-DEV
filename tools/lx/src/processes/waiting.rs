use std::hint::spin_loop;
use std::io::{Read, Write, pipe};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::thread::{scope, sleep, spawn};
use std::time::{Duration, Instant};

use crate::linux::Ending::{Exit, Signal};
use crate::linux::*;
use crate::memory::PAGE;
use crate::report::Report;
use crate::signals::{block, count_signal, is_in, pending, set_action};
use crate::waits::*;

/// Asks again and again for up to ten seconds.
pub fn soon(is_done: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while !is_done() {
        if start.elapsed() > Duration::from_secs(10) {
            return false;
        }
        sleep(Duration::from_millis(2));
    }
    true
}

fn check_crowd(report: &mut Report) {
    const READERS: usize = 40;
    const OF_PROCESS: i32 = 2;
    let (reader, mut writer) = pipe().expect("a pipe");
    let served = AtomicU32::new(0);
    scope(|scope| {
        for _ in 0..READERS {
            let mut reader = reader.try_clone().expect("dup");
            let served = &served;
            scope.spawn(move || {
                let len = reader.read(&mut [0]).unwrap_or(0);
                served.fetch_add(len as u32, SeqCst);
            });
        }
        sleep(Duration::from_millis(200));
        let before = now(OF_PROCESS);
        sleep(Duration::from_millis(300));
        let used = now(OF_PROCESS) - before;
        report.check(used < Duration::from_millis(60), format_args!("{READERS} readers of one pipe sleep: {used:?}"));
        writer.write_all(&[7; READERS]).expect("the readers wait");
        report.check(soon(|| served.load(SeqCst) == READERS as u32), "...and each gets its byte");
    });
}

/// What `ps` reads of a program can be gone while it reads.
fn check_looks_at_ending_programs(report: &mut Report) {
    const LONG: Duration = Duration::from_millis(1500);
    const FILES: [&str; 5] = ["cmdline", "environ", "stat", "statm", "smaps"];
    let start = Instant::now();
    let (looks, ended) = scope(|scope| {
        let lookers: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    let mut looks = 0;
                    while start.elapsed() < LONG {
                        let programs = std::fs::read_dir("/proc").expect("/proc").flatten().map(|entry| entry.path());
                        let numbers = programs.filter(|path| path.join("statm").exists());
                        let files = |path: std::path::PathBuf| FILES.map(|name| path.join(name));
                        looks += numbers.flat_map(files).filter(|file| std::fs::read(file).is_ok()).count();
                    }
                    looks
                })
            })
            .collect();
        let mut ended = 0;
        while start.elapsed() < LONG {
            ended += usize::from(in_child(|| 0).wait() == Exit(0));
        }
        (lookers.into_iter().map(|looker| looker.join().unwrap_or(0)).sum::<usize>(), ended)
    });
    report.check(looks > 0 && ended > 0, format_args!("{looks} looks at programs, of which {ended} ended meanwhile"));
}

fn check_signals_of_ends(report: &mut Report) {
    const ENDED: i32 = 17;
    const COUNT: usize = 100;
    count_signal(ENDED);
    block(ENDED, true);
    let forget_signal = || [false, true].map(|is_blocked| block(ENDED, is_blocked));
    let has_signal = || is_in(pending(), ENDED);
    let after_result = (0..COUNT).filter(|_| {
        let child = in_child(|| 0);
        while child.look().is_none() {
            spin_loop();
        }
        let has_come = has_signal();
        forget_signal();
        has_come
    });
    report.check_eq(after_result.count(), COUNT, "who has the result of a child has its signal too");
    let after_signal = (0..COUNT).filter(|_| {
        let child = in_child(|| 0);
        while !has_signal() {
            spin_loop();
        }
        let is_there = child.look().is_some();
        if !is_there {
            child.wait();
        }
        forget_signal();
        is_there
    });
    report.check_eq(after_signal.count(), COUNT, "...and who has the signal gets the result without waiting");
    block(ENDED, false);
    set_action(ENDED, 0, 0, 0).expect("sigaction");
}

pub fn lxwait(_: &[String]) -> i32 {
    const CHILDREN: i32 = 40;
    let mut report = Report::new("LXWAIT");
    check_crowd(&mut report);
    check_looks_at_ending_programs(&mut report);
    check_signals_of_ends(&mut report);
    let right = (0..CHILDREN).filter(|_| in_child(|| 7).wait() == Exit(7)).count();
    report.check_eq(right, CHILDREN as usize, "children end one after another");
    const AT_ONCE: usize = 100;
    let children: Vec<_> = (0..AT_ONCE)
        .map(|_| {
            in_child(|| {
                sleep(Duration::from_millis(300));
                9
            })
        })
        .collect();
    let right = children.into_iter().map(Child::wait).filter(|ending| *ending == Exit(9)).count();
    report.check_eq(right, AT_ONCE, "...and many at once");
    let child = in_child(|| {
        spawn(|| leave(23));
        loop {
            sleep(Duration::from_secs(1));
        }
    });
    report.check_eq(child.wait(), Exit(23), "a thread that is not the first ends its process");
    let child = in_child(|| {
        sleep(Duration::from_millis(300));
        11
    });
    report.check_eq(child.look(), None, "WNOHANG does not wait");
    let ending = std::cell::Cell::new(None);
    soon(|| {
        ending.set(child.look());
        ending.get().is_some()
    });
    report.check_eq(ending.get(), Some(Exit(11)), "...and finds the child when it has ended");
    const INTERRUPT: i32 = 2;
    let waits: [(&str, fn()); 2] =
        [("sleeps", || sleep(Duration::from_secs(20))), ("polls", || _ = poll(&mut [], None))];
    for (name, wait) in waits {
        let child = in_child(|| {
            wait();
            1
        });
        sleep(Duration::from_millis(100));
        let start = Instant::now();
        child.signal(INTERRUPT).expect("kill");
        let ending = child.wait();
        let is_soon = start.elapsed() < Duration::from_secs(2);
        report.check_eq(
            (ending, is_soon),
            (Signal(INTERRUPT), true),
            format_args!("a signal ends a child that {name}"),
        );
    }
    check_busy_threads(&mut report);
    report.check_eq(wait_for_any(), Err(ECHILD), "without children there is ECHILD");
    report.finish()
}

/// The threads start to wait just after the first one ended the process.
fn check_busy_threads(report: &mut Report) {
    const ROUNDS: u32 = 40;
    const THREADS: u64 = 3;
    let busy_for = |time: Duration| {
        let start = Instant::now();
        while start.elapsed() < time {
            std::hint::spin_loop();
        }
    };
    let ended = (0..ROUNDS).take_while(|_| {
        let child = in_child(|| {
            for thread in 1..=THREADS {
                spawn(move || {
                    busy_for(Duration::from_millis(2 * thread));
                    let never = AtomicU32::new(0);
                    futex_wait(never.as_ptr() as usize, 0, None)
                });
            }
            busy_for(Duration::from_millis(1));
            0
        });
        soon(|| child.look() == Some(Exit(0)))
    });
    report.check_eq(ended.count(), ROUNDS as usize, "a process ends while its other threads are busy");
}

/// Threads that wait forever in eight ways must not keep an ending process, nor its memory.
pub fn lxblocked(_: &[String]) -> i32 {
    static LOCKED: Mutex<()> = Mutex::new(());
    let (mut quiet, writer) = pipe().expect("a pipe");
    let (mut socket, other_end) = UnixStream::pair().expect("a pair of sockets");
    let event = event_file(0).expect("eventfd");
    let watched = Watch::new().expect("epoll_create1");
    watched.add(event.as_raw_fd(), POLL_IN, 0).expect("epoll_ctl");
    let mut child_reads = quiet.try_clone().expect("dup");
    let writer_number = writer.as_raw_fd();
    let _child = in_child(|| {
        close(writer_number);
        i32::from(child_reads.read(&mut [0]).is_err())
    });
    let _guard = LOCKED.lock();
    let quiet_number = quiet.as_raw_fd();
    let event_number = event.as_raw_fd();
    spawn(|| drop(LOCKED.lock()));
    spawn(move || quiet.read(&mut [0]));
    spawn(move || socket.read(&mut [0]));
    spawn(move || read(event_number, &mut [0; 8]));
    spawn(move || poll(&mut [Wanted { file: quiet_number, wanted: POLL_IN as i16, found: 0 }], None));
    spawn(move || watched.wait(None).len());
    spawn(wait_for_any);
    spawn(std::thread::park);
    sleep(Duration::from_millis(50));
    _ = &other_end;
    std::process::exit(0)
}

fn wait_with_a_deadline(report: &mut Report, what: &str, wait: impl Fn(Duration) -> Result<(), i32>) {
    const WAIT: Duration = Duration::from_millis(120);
    let start = Instant::now();
    let answer = wait(WAIT);
    let spent = start.elapsed();
    let is_right = (WAIT..WAIT * 4).contains(&spent);
    report.check(
        is_right && matches!(answer, Ok(()) | Err(ETIMEDOUT)),
        format_args!("{what} ends at its deadline: {answer:?} after {spent:?}"),
    );
}

/// The clock that a kernel counts waits with can move in steps longer than these waits.
fn check_short_waits(report: &mut Report) {
    const WAIT: Duration = Duration::from_millis(3);
    const TRIES: usize = 30;
    let word = AtomicU32::new(0);
    let least = |wait: &dyn Fn()| {
        let spent = (0..TRIES).map(|_| {
            let start = Instant::now();
            wait();
            start.elapsed()
        });
        spent.min().unwrap_or_default()
    };
    let shortest = [
        least(&|| _ = poll(&mut [], Some(3))),
        least(&|| _ = futex_wait(word.as_ptr().addr(), 0, Some(WAIT))),
        least(&|| _ = sleep_until(MONOTONIC, now(MONOTONIC) + WAIT)),
        least(&|| sleep(WAIT)),
    ];
    let is_right = shortest.iter().all(|spent| *spent >= WAIT);
    report.check(is_right, format_args!("poll, a futex and two ways to sleep never end early: {shortest:?}"));
}

fn check_late_waits(report: &mut Report) {
    const WAIT: Duration = Duration::from_micros(1500);
    const SOON: Duration = Duration::from_micros(400);
    const TRIES: usize = 101;
    let usual_delay = || {
        let mut late: Vec<_> = (0..TRIES)
            .map(|_| {
                let start = Instant::now();
                sleep(WAIT);
                start.elapsed() - WAIT
            })
            .collect();
        late.sort();
        late[TRIES / 2]
    };
    let alone = usual_delay();
    let is_over = AtomicBool::new(false);
    let beside_others = scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(1, usize::from) {
            scope.spawn(|| {
                while !is_over.load(SeqCst) {
                    spin_loop();
                }
            });
        }
        let delay = usual_delay();
        is_over.store(true, SeqCst);
        delay
    });
    let is_right = alone < SOON && beside_others < SOON;
    report.check(is_right, format_args!("sleep ends {alone:?} late, and {beside_others:?} next to busy threads"));
}

pub fn lxtime(_: &[String]) -> i32 {
    let mut report = Report::new("LXTIME");
    check_short_waits(&mut report);
    check_late_waits(&mut report);
    let word = AtomicU32::new(0);
    let place = word.as_ptr().addr();
    wait_with_a_deadline(&mut report, "FUTEX_WAIT", |wait| futex_wait(place, 0, Some(wait)).map(drop));
    wait_with_a_deadline(&mut report, "FUTEX_WAIT_BITSET until a time of the monotonic clock", |wait| {
        futex_wait_until(place, 0, now(MONOTONIC) + wait, false).map(drop)
    });
    wait_with_a_deadline(&mut report, "FUTEX_WAIT_BITSET until a time of day", |wait| {
        futex_wait_until(place, 0, now(REAL_TIME) + wait, true).map(drop)
    });
    wait_with_a_deadline(&mut report, "clock_nanosleep until a time", |wait| {
        sleep_until(MONOTONIC, now(MONOTONIC) + wait)
    });
    let past = Instant::now();
    sleep_until(MONOTONIC, Duration::ZERO).ok();
    report.check(past.elapsed() < Duration::from_millis(50), "a deadline that has passed does not wait");
    let times: Vec<_> = (0..200_000).map(|_| now(MONOTONIC)).collect();
    report.check(times.is_sorted(), "the clock never goes back");
    let steps = times.windows(2).map(|pair| pair[1].saturating_sub(pair[0])).filter(|step| !step.is_zero());
    let step = steps.min().unwrap_or(Duration::MAX);
    report.check(step < Duration::from_millis(1), "it moves in steps below a millisecond");
    report.check(step_of_clock(MONOTONIC) <= step * 4, "clock_getres does not promise less than that");
    let drift = (now(MONOTONIC), now(REAL_TIME));
    sleep(Duration::from_millis(300));
    let passed = (now(MONOTONIC) - drift.0, now(REAL_TIME) - drift.1);
    report.check(passed.0.abs_diff(passed.1) < Duration::from_millis(20), "both clocks run at the same speed");
    report.finish()
}

fn check_scripts(report: &mut Report) {
    const SCRIPT: &str = "/tmp/lxbox-script";
    let write = |content: &str| {
        std::fs::write(SCRIPT, content).expect(SCRIPT);
        std::fs::set_permissions(SCRIPT, std::fs::Permissions::from_mode(0o755)).expect(SCRIPT);
    };
    let own = std::env::current_exe().expect("/proc/self/exe");
    write(&format!("#!{} lxbox\nnot read by anyone", own.display()));
    let output = Command::new(SCRIPT).arg("as-script").output().expect(SCRIPT);
    report.check_eq(output.status.code(), Some(7), "a script starts the interpreter in its first line");
    report.check_eq(output.stdout.trim_ascii_end(), SCRIPT.as_bytes(), "...with its own name before the arguments");
    write("echo without a first line");
    let error = Command::new(SCRIPT).spawn().map_err(|error| error.raw_os_error()).err();
    report.check_eq(error, Some(Some(ENOEXEC)), "a file that is no program is ENOEXEC, so that a shell runs it");
    std::fs::remove_file(SCRIPT).expect(SCRIPT);
}

pub fn lxbox(arguments: &[String]) -> i32 {
    match arguments {
        [script, word] if word == "as-script" => {
            println!("{script}");
            return 7;
        }
        [part, words @ ..] if part == "echo" => {
            words.iter().for_each(|word| println!("{word}"));
            return 0;
        }
        [part] if part == "wc" => return std::io::stdin().lines().count() as i32,
        _ => {}
    }
    let mut report = Report::new("LXBOX");
    let out = duplicate(1, None, 0).expect("dup");
    report.check_eq(duplicate(out, Some(30), O_CLOEXEC), Ok(30), "dup3 to a number");
    report.check_eq(control(30, F_GETFD, 0), Ok(1), "...with O_CLOEXEC sets FD_CLOEXEC");
    report.check_eq(duplicate(out, Some(31), 0), Ok(31), "dup3 without it");
    report.check_eq(control(31, F_GETFD, 0), Ok(0), "...leaves FD_CLOEXEC clear");
    report.check_eq(duplicate(out, Some(out), 0), Err(EINVAL), "dup3 of a descriptor to itself is refused");
    [out, 30, 31].into_iter().for_each(close);
    check_scripts(&mut report);
    let error = Command::new("/tmp/no-such-program").spawn().map_err(|error| error.kind()).err();
    report.check_eq(error, Some(std::io::ErrorKind::NotFound), "starting a program that is not there is an error");
    let run = |words: &[&str], input: Stdio, output: Stdio| {
        let mut command = Command::new("/proc/self/exe");
        command.arg("lxbox").args(words).stdin(input).stdout(output).spawn().expect("a child")
    };
    let words: Vec<String> = (0..3000).map(|number| number.to_string()).collect();
    let output = Command::new("/proc/self/exe").args(["lxbox", "echo"]).args(&words).output().expect("a child");
    report.check(output.stdout == (words.join("\n") + "\n").as_bytes(), "a program gets all of 3000 arguments");
    let error = Command::new("/proc/self/exe").arg("x".repeat(200_000)).spawn().map_err(|error| error.raw_os_error());
    report.check_eq(error.err(), Some(Some(E2BIG)), "...and one that is too long is refused");
    let mut writer = run(&["echo", "one", "two", "three", "four"], Stdio::null(), Stdio::piped());
    let between = writer.stdout.take().expect("a pipe");
    let counted = run(&["wc"], between.into(), Stdio::inherit()).wait().expect("wait4").code();
    let written = writer.wait().expect("wait4").code();
    report.check_eq((counted, written), (Some(4), Some(0)), "one program counts the lines of another through a pipe");
    report.finish()
}

pub fn lxstress(_: &[String]) -> i32 {
    const THREADS: usize = 8;
    let mut report = Report::new("LXSTRESS");
    let churn = |seed: usize| {
        for round in 0..120 {
            let len = [PAGE, 16 * PAGE, 2 << 20, (2 << 20) + PAGE, 1 << 20][(round + seed) % 5];
            let map = Map::anonymous(len);
            [0, len / 2, len - 1].into_iter().for_each(|at| map.set(at, round as u8));
            if round % 4 == 0 {
                map.protect(0, PAGE, READ).expect("mprotect");
            }
            if round % 8 == 0 && len > 2 * PAGE {
                map.cut(PAGE, PAGE).expect("munmap");
            }
            if let Ok(file) = std::fs::File::open("/proc/self/exe") {
                let part = Map::new(PAGE, READ, PRIVATE, Some((std::os::fd::AsFd::as_fd(&file), round % 16 * PAGE)));
                std::hint::black_box(part.expect("a mapped file").get::<u8>(0));
            }
        }
    };
    let word = AtomicU32::new(0);
    for generation in 0..2 {
        scope(|scope| {
            for seed in 0..THREADS {
                let word = &word;
                scope.spawn(move || {
                    churn(seed);
                    for _ in 0..60 {
                        let place = word.as_ptr().addr();
                        let value = word.fetch_add(1, SeqCst) + 1;
                        futex_wake(place, 2).ok();
                        futex_wait(place, value, Some(Duration::from_millis(5))).ok();
                    }
                });
            }
        });
        report.check(true, format_args!("generation {generation} of {THREADS} threads maps, splits, waits and ends"));
    }
    std::io::stdout().flush().ok();
    report.finish()
}
