use std::fs::{File, remove_file};
use std::os::fd::AsRawFd;

use crate::linux::Ending::Exit;
use crate::linux::{EAGAIN, EINVAL, control, in_child, result};
use crate::report::Report;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Range {
    pub kind: i16,
    pub from: i16,
    pub start: i64,
    pub len: i64,
    pub holder: i32,
}

pub const TO_WRITE: i16 = 1;
pub const UNLOCKED: i16 = 2;
const FROM_START: i16 = 0;
const FROM_END: i16 = 2;
pub const GET: i32 = 5;
pub const SET: i32 = 6;

fn range(kind: i16, from: i16) -> Range {
    Range { kind, from, start: 0, len: 8, holder: 0 }
}

fn ask(file: &File, command: i32, range: &mut Range) -> Result<i32, i32> {
    control(file.as_raw_fd(), command, (&raw mut *range).addr())
}

unsafe extern "C" {
    fn flock(file: i32, operation: i32) -> i32;
}

const WHOLE_NOW: i32 = 2 | 4;
const RELEASE: i32 = 8;

fn whole(file: &File, operation: i32) -> Result<i32, i32> {
    // SAFETY: always sound.
    result(unsafe { flock(file.as_raw_fd(), operation) })
}

pub fn lxlock(_: &[String]) -> i32 {
    const PATH: &str = "/tmp/lxlock.dat";
    const UNKNOWN: i32 = 9999;
    let mut report = Report::new("LXLOCK");
    std::fs::write(PATH, "0123456789abcdef").expect(PATH);
    let open = || File::options().read(true).write(true).open(PATH).expect(PATH);
    let file = open();
    report.check_eq(ask(&file, SET, &mut range(TO_WRITE, FROM_START)), Ok(0), "F_SETLK");
    let mut mine = range(TO_WRITE, FROM_START);
    let answer = ask(&file, GET, &mut mine);
    report.check_eq((answer, mine.kind), (Ok(0), UNLOCKED), "F_GETLK finds no lock of another process");
    report.check_eq(ask(&file, SET, &mut range(TO_WRITE, FROM_END)), Ok(0), "F_SETLK from the end of the file");
    let holder = std::process::id() as i32;
    let child = in_child(|| {
        let file = open();
        let refused = ask(&file, SET, &mut range(TO_WRITE, FROM_START)) == Err(EAGAIN);
        let mut found = range(TO_WRITE, FROM_START);
        let named = ask(&file, GET, &mut found) == Ok(0) && (found.kind, found.holder) == (TO_WRITE, holder);
        i32::from(!refused) | i32::from(!named) << 1
    });
    report.check_eq(child.wait(), Exit(0), "another process is refused, and F_GETLK names the holder");
    report.check_eq(ask(&file, SET, &mut range(UNLOCKED, FROM_START)), Ok(0), "F_UNLCK");
    let takes = in_child(|| i32::from(ask(&open(), SET, &mut range(TO_WRITE, FROM_START)).is_err()));
    report.check_eq(takes.wait(), Exit(0), "...lets another process take it");
    report.check_eq(control(file.as_raw_fd(), UNKNOWN, 0), Err(EINVAL), "an unknown fcntl command is EINVAL");
    report.check_eq(whole(&file, WHOLE_NOW), Ok(0), "flock");
    let refused = in_child(|| i32::from(whole(&open(), WHOLE_NOW).is_ok()));
    report.check_eq(refused.wait(), Exit(0), "...refuses another process");
    report.check_eq(whole(&file, RELEASE), Ok(0), "...and lets go");
    remove_file(PATH).expect(PATH);
    report.finish()
}
