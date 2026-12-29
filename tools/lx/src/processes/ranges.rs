use std::fs::{File, remove_file};
use std::io::{Read, Write, pipe};
use std::os::fd::AsRawFd;
use std::thread::sleep;
use std::time::Duration;

use super::locks::{GET, Range, SET, TO_WRITE, UNLOCKED};
use crate::linux::Ending::Exit;
use crate::linux::{EAGAIN, EBADF, EINTR, EINVAL, control, in_child};
use crate::report::Report;
use crate::signals::{ALARM, count_signal};

const TO_READ: i16 = 0;
const SET_AND_WAIT: i32 = 7;
const GET_OF_OPENING: i32 = 36;
const SET_OF_OPENING: i32 = 37;
const EDEADLK: i32 = 35;
const PATH: &str = "/tmp/lxranges.dat";
const SOON: Duration = Duration::from_millis(50);

unsafe extern "C" {
    fn setitimer(which: i32, new: *const [i64; 4], old: *mut [i64; 4]) -> i32;
}

fn open() -> File {
    File::options().read(true).write(true).open(PATH).expect(PATH)
}

fn ask(file: &impl AsRawFd, command: i32, kind: i16, start: i64, len: i64) -> Result<Range, i32> {
    let mut range = Range { kind, from: 0, start, len, holder: 0 };
    control(file.as_raw_fd(), command, (&raw mut range).addr()).map(|_| range)
}

fn bits_refused_to_others(kind: i16) -> i32 {
    let child = in_child(|| {
        let file = open();
        let is_free = |start| ask(&file, GET, kind, start, 1).is_ok_and(|found| found.kind == UNLOCKED);
        (0..8).map(|start| i32::from(!is_free(start)) << start).sum()
    });
    let Exit(bits) = child.wait() else { return -1 };
    bits
}

fn check_parts(report: &mut Report) {
    let file = open();
    let set = |kind, start, len| ask(&file, SET, kind, start, len).map(|_| ());
    report.check_eq(set(TO_WRITE, 0, 8), Ok(()), "a lock on eight bytes");
    report.check_eq(set(UNLOCKED, 2, 2), Ok(()), "...of which two are given up");
    report.check_eq(bits_refused_to_others(TO_WRITE), 0b1111_0011, "...so others get only those");
    report.check_eq(set(TO_READ, 4, 2), Ok(()), "two more become a lock to read");
    report.check_eq(bits_refused_to_others(TO_READ), 0b1100_0011, "...which others can share");
    report.check_eq(set(TO_WRITE, 2, 4), Ok(()), "the gap and those are taken to write");
    let child = in_child(|| {
        let found = ask(&open(), GET, TO_WRITE, 5, 1);
        i32::from(found.is_ok_and(|found| (found.start, found.len) == (0, 8)))
    });
    report.check_eq(child.wait(), Exit(1), "...and all is one lock again");
    report.check_eq(set(UNLOCKED, 8, -2), Ok(()), "a negative length goes backwards");
    report.check_eq(bits_refused_to_others(TO_WRITE), 0b0011_1111, "...from there");
    report.check_eq(set(9, 0, 1), Err(EINVAL), "an unknown kind of lock is EINVAL");
    let only_read = File::open(PATH).expect(PATH);
    let refusal = ask(&only_read, SET, TO_WRITE, 0, 1).err();
    report.check_eq(refusal, Some(EBADF), "a lock to write needs a file that is open to write");
    drop(only_read);
    report.check_eq(bits_refused_to_others(TO_WRITE), 0, "closing any descriptor of the file gives up all of them");
}

fn check_openings(report: &mut Report) {
    let (first, second) = (open(), open());
    let set = |file: &File, kind| ask(file, SET_OF_OPENING, kind, 0, 4).map(|_| ());
    report.check_eq(set(&first, TO_WRITE), Ok(()), "F_OFD_SETLK");
    report.check_eq(set(&second, TO_WRITE), Err(EAGAIN), "...refuses another opening in the same process");
    let refusal = ask(&first, SET, TO_WRITE, 0, 1).err();
    report.check_eq(refusal, Some(EAGAIN), "...and the process itself");
    let holder = ask(&second, GET_OF_OPENING, TO_WRITE, 0, 1).map(|found| found.holder);
    report.check_eq(holder, Ok(-1), "...and has no process as its holder");
    let child = in_child(|| i32::from(set(&first, TO_WRITE).is_err()));
    report.check_eq(child.wait(), Exit(0), "a child with the same opening has the lock too");
    drop(open());
    report.check_eq(set(&second, TO_WRITE), Err(EAGAIN), "it outlives another descriptor of the file");
    drop(first);
    report.check_eq(set(&second, TO_WRITE), Ok(()), "...but not its own");
}

fn check_waits(report: &mut Report) {
    let file = open();
    ask(&file, SET, TO_WRITE, 0, 1).expect("a lock");
    let child = in_child(|| {
        count_signal(ALARM);
        // SAFETY: the kernel reads the time from an array that is a constant.
        unsafe { setitimer(0, &[0, 0, 0, SOON.as_micros() as i64], std::ptr::null_mut()) };
        i32::from(ask(&open(), SET_AND_WAIT, TO_WRITE, 0, 1).err() != Some(EINTR))
    });
    report.check_eq(child.wait(), Exit(0), "a signal ends the wait for a lock");
    let (mut is_set, mut tells) = pipe().expect("a pipe");
    let child = in_child(|| {
        let file = open();
        let has_second = ask(&file, SET, TO_WRITE, 1, 1).is_ok() && tells.write_all(b"x").is_ok();
        i32::from(!has_second || ask(&file, SET_AND_WAIT, TO_WRITE, 0, 1).is_err())
    });
    is_set.read_exact(&mut [0]).expect("the child's lock");
    sleep(SOON);
    let refusal = ask(&file, SET_AND_WAIT, TO_WRITE, 1, 1).err();
    report.check_eq(refusal, Some(EDEADLK), "two processes that wait for each other are found");
    report.check_eq(child.look(), None, "...and the other one still waits");
    ask(&file, SET, UNLOCKED, 0, 1).expect("the end of the lock");
    report.check_eq(child.wait(), Exit(0), "...until the lock is free");
}

pub fn lxranges(_: &[String]) -> i32 {
    let mut report = Report::new("LXRANGES");
    std::fs::write(PATH, "0123456789abcdef").expect(PATH);
    check_parts(&mut report);
    check_openings(&mut report);
    check_waits(&mut report);
    let (_reader, writer) = pipe().expect("a pipe");
    report.check_eq(ask(&writer, SET, TO_WRITE, 0, 1).map(|_| ()), Ok(()), "a pipe can be locked, as make does");
    let child = in_child(|| i32::from(ask(&writer, SET, TO_WRITE, 0, 1).err() != Some(EAGAIN)));
    report.check_eq(child.wait(), Exit(0), "...so that others wait");
    remove_file(PATH).expect(PATH);
    report.finish()
}
