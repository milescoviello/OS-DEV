use std::ffi::{CString, c_char, c_int};
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

use crate::linux::Ending::{Exit, Signal};
use crate::linux::*;
use crate::report::Report;
use crate::signals::{ALARM, IGNORE, USR1, USR2, WITH_CONTEXT, count, send_to_self, set_action};
use crate::waits::raw_call;

const HANG_UP: i32 = 1;
const TERMINATE: i32 = 15;
const EPERM: i32 = 1;

unsafe extern "C" {
    fn execv(path: *const c_char, arguments: *const *const c_char) -> c_int;
    fn sigprocmask(how: c_int, mask: *const [u64; 16], old: *mut [u64; 16]) -> c_int;
    fn sigpending(set: *mut [u64; 16]) -> c_int;
    fn signal(signal: c_int, handler: usize) -> usize;
    fn alarm(seconds: u32) -> u32;
    fn setsid() -> c_int;
}

const fn bit(signal: i32) -> u64 {
    1 << (signal - 1)
}

fn block(signals: u64) -> u64 {
    const MORE: c_int = 0;
    let (mask, mut before): ([u64; 16], [u64; 16]) =
        (std::array::from_fn(|at| if at == 0 { signals } else { 0 }), [0; 16]);
    // SAFETY: the kernel reads one mask and writes the other.
    result(unsafe { sigprocmask(MORE, &mask, &mut before) }).expect("sigprocmask");
    before[0]
}

/// The standard library empties the mask before it replaces a program.
fn replace_with(argument: &str) -> i32 {
    let words = ["/proc/self/exe", "lxexec", argument].map(|word| CString::new(word).expect("a word"));
    let places = [words[0].as_ptr(), words[1].as_ptr(), words[2].as_ptr(), std::ptr::null()];
    // SAFETY: the words and their list live until the call fails.
    unsafe { execv(places[0], places.as_ptr()) };
    100
}

fn what_is_left() -> i32 {
    let mut waiting = [0; 16];
    // SAFETY: the kernel writes one mask.
    result(unsafe { sigpending(&mut waiting) }).expect("sigpending");
    let blocked = block(0);
    // SAFETY: nothing else in this process uses signals.
    let handlers = [USR2, HANG_UP].map(|number| unsafe { signal(number, 0) });
    let checks = [
        waiting[0] == bit(USR1),
        blocked & (bit(USR1) | bit(TERMINATE)) == bit(USR1) | bit(TERMINATE),
        handlers == [IGNORE, 0],
    ];
    checks.iter().enumerate().map(|(at, is_right)| if *is_right { 0 } else { 1 << at }).sum()
}

fn check_signals(report: &mut Report) {
    let child = in_child(|| {
        block(bit(USR1) | bit(TERMINATE));
        // SAFETY: the signal is blocked.
        unsafe { send_to_self(USR1) };
        set_action(USR2, IGNORE, 0, 0).expect("sigaction");
        set_action(HANG_UP, count as *const () as usize, WITH_CONTEXT, 0).expect("sigaction");
        replace_with("signals")
    });
    report.check_eq(child.wait(), Exit(0), "a new program keeps what the old one blocked, ignored and had waiting");
    let child = in_child(|| {
        // SAFETY: ends the child in a second.
        unsafe { alarm(1) };
        replace_with("sleeps")
    });
    report.check_eq(child.wait(), Signal(ALARM), "...and its alarm");
}

fn check_hang_up(report: &mut Report) {
    let sleeper = Command::new("nohup")
        .arg(std::env::current_exe().expect("/proc/self/exe"))
        .args(["lxexec", "sleeps"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut sleeper) = sleeper else { return report.say("no nohup here") };
    sleep(Duration::from_millis(500));
    Child(sleeper.id() as i32).signal(HANG_UP).expect("kill");
    sleep(Duration::from_millis(200));
    report.check(sleeper.try_wait().is_ok_and(|ending| ending.is_none()), "nohup keeps a program alive");
    sleeper.kill().and_then(|()| sleeper.wait()).expect("kill");
}

fn check_leaders(report: &mut Report) {
    let child = in_child(|| {
        // SAFETY: always sound.
        let answers = [0; 2].map(|_| result(unsafe { setsid() }).map(|id| id > 0));
        i32::from(answers != [Ok(true), Err(EPERM)])
    });
    report.check_eq(child.wait(), Exit(0), "who leads a session cannot start another");
}

fn check_who(report: &mut Report) {
    const GET_POLICY: i64 = 145;
    const GET_CPUS: i64 = 204;
    const OPEN_PROCESS: i64 = 434;
    const SEND_BY_FILE: i64 = 424;
    let nobody = i32::MAX as usize;
    let mut mask = [0_u64; 16];
    let room = mask.as_mut_ptr().addr();
    let answers = [
        raw_call(GET_POLICY, [usize::MAX, 0, 0, 0]),
        raw_call(GET_POLICY, [nobody, 0, 0, 0]),
        raw_call(GET_CPUS, [nobody, 128, room, 0]),
        raw_call(OPEN_PROCESS, [usize::MAX, 0, 0, 0]),
        raw_call(OPEN_PROCESS, [nobody, 0, 0, 0]),
    ];
    let wanted = [Err(EINVAL), Err(ESRCH), Err(ESRCH), Err(EINVAL), Err(ESRCH)];
    report.check_eq(answers, wanted, "a process that is not there has no policy, no CPUs and no file");
    let directory = std::fs::File::open("/proc/self").expect("/proc/self");
    let send = |number: i32| raw_call(SEND_BY_FILE, [number as usize, 0, 0, 0]);
    let program = std::fs::File::open("/proc/self/exe").expect("the program");
    let answers = [send(directory.as_raw_fd()), send(program.as_raw_fd())];
    report.check_eq(
        answers,
        [Ok(0), Err(EBADF)],
        "a directory in /proc stands for its process, and no other file does",
    );
}

pub fn lxexec(arguments: &[String]) -> i32 {
    match arguments.first().map(String::as_str) {
        Some("signals") => return what_is_left(),
        Some("sleeps") => {
            sleep(Duration::from_secs(5));
            return 0;
        }
        _ => {}
    }
    let mut report = Report::new("LXEXEC");
    check_signals(&mut report);
    check_hang_up(&mut report);
    check_leaders(&mut report);
    check_who(&mut report);
    report.finish()
}
