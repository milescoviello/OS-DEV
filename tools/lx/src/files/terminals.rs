use std::ffi::{c_char, c_int, c_void};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::ptr::null_mut;

use crate::linux::{F_SETFL, O_NONBLOCK, control, result};
use crate::report::Report;
use crate::waits::{POLL_OUT, state_of};

unsafe extern "C" {
    fn openpty(
        master: *mut c_int,
        slave: *mut c_int,
        name: *mut c_char,
        settings: *mut c_void,
        size: *mut c_void,
    ) -> c_int;
    fn tcgetattr(file: c_int, settings: *mut [u32; 15]) -> c_int;
    fn cfmakeraw(settings: *mut [u32; 15]);
    fn tcsetattr(file: c_int, when: c_int, settings: *const [u32; 15]) -> c_int;
}

fn open_terminal() -> [File; 2] {
    let (mut master, mut slave) = (0, 0);
    // SAFETY: the kernel writes two descriptors, which nobody else owns.
    let files = unsafe {
        result(openpty(&mut master, &mut slave, null_mut(), null_mut(), null_mut())).expect("openpty");
        [File::from_raw_fd(master), File::from_raw_fd(slave)]
    };
    let mut settings = [0; 15];
    // SAFETY: the structure has the 60 bytes of glibc.
    unsafe {
        result(tcgetattr(slave, &mut settings)).expect("tcgetattr");
        cfmakeraw(&mut settings);
        result(tcsetattr(slave, 0, &settings)).expect("tcsetattr");
    }
    files.iter().for_each(|file| _ = control(file.as_raw_fd(), F_SETFL, O_NONBLOCK as usize).expect("F_SETFL"));
    files
}

fn count(run: impl FnMut() -> std::io::Result<usize>) -> usize {
    let mut run = run;
    std::iter::from_fn(|| run().ok().filter(|&len| len > 0)).sum()
}

pub fn lxpty(_: &[String]) -> i32 {
    let mut report = Report::new("LXPTY");
    let [mut master, mut slave] = open_terminal();
    let mut bytes = [0; 8];
    master.write_all(b"hi").expect("two bytes");
    report.check(
        slave.read(&mut bytes).ok() == Some(2) && bytes.starts_with(b"hi"),
        "the slave reads what the master writes",
    );
    let written = count(|| master.write(&[b'x'; 1024]));
    report.check(written > 0, "a full terminal refuses more instead of losing it");
    report.check_eq(state_of(master.as_raw_fd(), POLL_OUT, 0), 0, "...and poll says that it is full");
    let read = count(|| slave.read(&mut [0; 4096]));
    report.check_eq(read, written, "the slave reads every byte the master was told it wrote");
    report.check_eq(state_of(master.as_raw_fd(), POLL_OUT, 0), POLL_OUT, "...and there is room again");
    report.finish()
}
