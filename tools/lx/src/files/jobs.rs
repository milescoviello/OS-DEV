use std::ffi::{c_char, c_int, c_void};
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

use crate::linux::{ANONYMOUS, Child, Map, READ, SHARED, WRITE, close, in_child, last_error, read, result};
use crate::report::Report;
use crate::signals::{Context, Handler, RESTART, set_action};
use crate::waits::thread_id;

const HANG_UP: i32 = 1;
const KILL: i32 = 9;
const ALARM: i32 = 14;
const CONTINUE: i32 = 18;
const STOP: i32 = 19;
const STOP_FROM_TERMINAL: i32 = 20;
const READS_BEHIND: i32 = 21;

const SEES_STOPS: i32 = 2;
const SEES_GOING_ON: i32 = 8;
const GOES_ON: i32 = 0xFFFF;
const EINTR: i32 = 4;

unsafe extern "C" {
    fn openpty(
        master: *mut c_int,
        slave: *mut c_int,
        name: *mut c_char,
        settings: *mut c_void,
        size: *mut c_void,
    ) -> c_int;
    fn login_tty(slave: c_int) -> c_int;
    fn setpgid(process: c_int, group: c_int) -> c_int;
    fn tcsetpgrp(file: c_int, group: c_int) -> c_int;
    fn waitpid(id: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn getpid() -> c_int;
    fn alarm(seconds: u32) -> u32;
}

const fn stopped_by(signal: i32) -> i32 {
    signal << 8 | 0x7F
}

fn next_status(child: &Child, options: i32) -> i32 {
    let mut status = 0;
    // SAFETY: the kernel writes one int.
    let id = unsafe { waitpid(child.id(), &mut status, options) };
    if id == child.id() { status } else { -last_error() }
}

fn check_numbers(report: &mut Report) {
    // SAFETY: always sound.
    let own = unsafe { getpid() };
    let other = spawn(thread_id).join().expect("a thread");
    report.check(thread_id() == own, "the first thread has the number of the process");
    report.check(other != own, "...and another thread a different one");
    let child = in_child(|| {
        // SAFETY: as above.
        i32::from(thread_id() != unsafe { getpid() })
    });
    report.check_eq(next_status(&child, 0), 0, "...also in a child");
}

fn check_stops(report: &mut Report) {
    let shared = Map::new(4096, READ | WRITE, SHARED | ANONYMOUS, None).expect("shared memory");
    let child = in_child(|| {
        spawn(|| sleep(Duration::from_secs(20)));
        let counter = &shared;
        std::thread::scope(|scope| {
            scope.spawn(|| (1..u64::MAX).for_each(|count| counter.set(0, count)));
        });
        0
    });
    while shared.get::<u64>(0) == 0 {
        sleep(Duration::from_millis(1));
    }
    child.signal(STOP).expect("kill");
    report.check_eq(
        next_status(&child, SEES_STOPS),
        stopped_by(STOP),
        "waitpid with WUNTRACED sees that a child stopped",
    );
    let before = shared.get::<u64>(0);
    sleep(Duration::from_millis(50));
    report.check_eq(shared.get::<u64>(0), before, "...with all of its threads");
    child.signal(CONTINUE).expect("kill");
    report.check_eq(next_status(&child, SEES_GOING_ON), GOES_ON, "WCONTINUED sees that it goes on");
    sleep(Duration::from_millis(20));
    report.check(shared.get::<u64>(0) > before, "...and it does");
    child.signal(STOP).expect("kill");
    report.check_eq(next_status(&child, SEES_STOPS), stopped_by(STOP), "it stops again");
    child.signal(KILL).expect("kill");
    report.check_eq(next_status(&child, 0), KILL, "a stopped child can be killed");
}

fn open_terminal() -> [File; 2] {
    let (mut master, mut slave) = (0, 0);
    // SAFETY: the kernel writes two descriptors, which nobody else owns.
    unsafe {
        result(openpty(&mut master, &mut slave, null_mut(), null_mut(), null_mut())).expect("openpty");
        [File::from_raw_fd(master), File::from_raw_fd(slave)]
    }
}

fn put_in_front(terminal: &File, child: &Child) {
    // SAFETY: the child belongs to the caller, and the terminal to its session.
    unsafe {
        setpgid(child.id(), child.id());
        tcsetpgrp(terminal.as_raw_fd(), child.id());
    }
}

fn read_a_byte() -> i32 {
    i32::from(read(0, &mut [0]) != Ok(1))
}

fn run_jobs(terminal: &File) -> i32 {
    set_action(22, 1, 0, 0).expect("sigaction");
    let job = in_child(|| {
        sleep(Duration::from_millis(100));
        read_a_byte()
    });
    put_in_front(terminal, &job);
    (&*terminal).write_all(b"ready").expect("the terminal");
    if next_status(&job, SEES_STOPS) != stopped_by(STOP_FROM_TERMINAL) {
        return 1;
    }
    // SAFETY: the terminal belongs to this session.
    unsafe { tcsetpgrp(terminal.as_raw_fd(), getpid()) };
    job.signal(CONTINUE).expect("kill");
    if next_status(&job, SEES_STOPS) != stopped_by(READS_BEHIND) {
        return 2;
    }
    put_in_front(terminal, &job);
    job.signal(CONTINUE).expect("kill");
    (&*terminal).write_all(b"front").expect("the terminal");
    if next_status(&job, SEES_STOPS) != 0 { 3 } else { 0 }
}

fn wait_for_text(master: &mut File, wanted: &[u8]) -> bool {
    let mut seen = Vec::new();
    let mut byte = [0];
    while !seen.ends_with(wanted) {
        if master.read_exact(&mut byte).is_err() {
            return false;
        }
        seen.push(byte[0]);
    }
    true
}

fn check_jobs(report: &mut Report) {
    const CTRL_Z: u8 = 26;
    let [mut master, slave] = open_terminal();
    let shell = in_child(|| {
        // SAFETY: the child gets a session of its own with this terminal.
        unsafe { result(login_tty(slave.as_raw_fd())) }.expect("login_tty");
        // SAFETY: the descriptor of the standard input stays open.
        let terminal = std::mem::ManuallyDrop::new(unsafe { File::from_raw_fd(0) });
        run_jobs(&terminal)
    });
    drop(slave);
    report.check(wait_for_text(&mut master, b"ready"), "a shell starts a job in front");
    master.write_all(&[CTRL_Z]).expect("a key");
    report.check(wait_for_text(&mut master, b"front"), "Ctrl-Z stops it, and behind the shell so does a read");
    master.write_all(b"x\r").expect("a line");
    report.check_eq(next_status(&shell, 0), 0, "...and it reads its line once it is in front again");
}

fn check_end_of_terminal(report: &mut Report) {
    let [mut master, slave] = open_terminal();
    let shell = in_child(|| {
        close(master.as_raw_fd());
        // SAFETY: as in `check_jobs`.
        unsafe { result(login_tty(slave.as_raw_fd())) }.expect("login_tty");
        println!("ready");
        sleep(Duration::from_secs(20));
        0
    });
    drop(slave);
    let is_ready = wait_for_text(&mut master, b"ready");
    drop(master);
    let start = Instant::now();
    let status = next_status(&shell, 0);
    let is_soon = start.elapsed() < Duration::from_secs(5);
    report.check(is_ready && is_soon && status == HANG_UP, format_args!("the end of a terminal is a SIGHUP: {status}"));
}

static ALARMS: AtomicU32 = AtomicU32::new(0);

extern "C" fn count_alarm(_: c_int, _: *mut u8, _: *mut Context) {
    ALARMS.fetch_add(1, SeqCst);
}

fn check_interrupted_reads(report: &mut Report) {
    let (mut from, mut to) = std::io::pipe().expect("pipe");
    set_action(ALARM, count_alarm as Handler as usize, 0, 0).expect("sigaction");
    // SAFETY: the handler above only counts.
    unsafe { alarm(1) };
    let error = from.read(&mut [0]).err();
    report.check_eq(error.as_ref().map(std::io::Error::kind), Some(ErrorKind::Interrupted), "a handler ends a read");
    report.check_eq(error.and_then(|error| error.raw_os_error()), Some(EINTR), "...with EINTR");
    set_action(ALARM, count_alarm as Handler as usize, RESTART, 0).expect("sigaction");
    let writer = spawn(move || {
        sleep(Duration::from_millis(1500));
        to.write_all(b"x")
    });
    // SAFETY: as above.
    unsafe { alarm(1) };
    let len = from.read(&mut [0]).ok();
    report.check_eq((len, ALARMS.load(SeqCst)), (Some(1), 2), "with SA_RESTART it goes on after the handler");
    writer.join().expect("the writer").expect("a byte");
}

pub fn lxjobs(_: &[String]) -> i32 {
    let mut report = Report::new("LXJOBS");
    check_numbers(&mut report);
    check_stops(&mut report);
    check_jobs(&mut report);
    check_end_of_terminal(&mut report);
    check_interrupted_reads(&mut report);
    report.finish()
}
