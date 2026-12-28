use std::ffi::{CStr, c_char, c_int, c_void};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::linux::Ending::{Exit, Signal};
use crate::linux::{F_SETFL, O_NONBLOCK, control, in_child, result};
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
    fn ptsname(master: c_int) -> *const c_char;
    fn ttyname(file: c_int) -> *const c_char;
    fn setsid() -> c_int;
    fn setpgid(process: c_int, group: c_int) -> c_int;
    fn tcsetpgrp(file: c_int, group: c_int) -> c_int;
    fn tcgetpgrp(file: c_int) -> c_int;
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

fn name_of(name: *const c_char) -> Option<PathBuf> {
    // SAFETY: the C library answers with null or a text of its own, which is copied before the next call.
    (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned().into())
}

fn check_without_terminal(report: &mut Report) {
    const ENXIO: i32 = 6;
    let child = in_child(|| {
        // SAFETY: this child is not the leader of a group yet, and starts a session of its own.
        unsafe { setsid() };
        File::open("/dev/tty").map_or_else(|error| error.raw_os_error().unwrap_or(1), |_| 0)
    });
    report.check_eq(child.wait(), Exit(ENXIO), "/dev/tty is not there without a terminal");
}

fn check_session(report: &mut Report) {
    const INTERRUPT: i32 = 2;
    let (mut master, mut slave) = (0, 0);
    // SAFETY: as in `open_terminal`.
    let mut master = unsafe {
        result(openpty(&mut master, &mut slave, null_mut(), null_mut(), null_mut())).expect("openpty");
        File::from_raw_fd(master)
    };
    // SAFETY: both only look at the descriptor.
    let names = unsafe { [name_of(ptsname(master.as_raw_fd())), name_of(ttyname(slave))] };
    report.check(names[0].is_some() && names[0] == names[1], format_args!("both sides know its name: {names:?}"));
    let name = names[0].clone().expect("a name");
    let login = in_child(|| {
        // SAFETY: this child is not the leader of a group yet, and starts a session of its own.
        unsafe { setsid() };
        let own = File::options().read(true).write(true).open(&name).expect("the terminal");
        let mut same = File::options().write(true).open("/dev/tty").expect("/dev/tty");
        let in_front = in_child(|| {
            sleep(Duration::from_secs(20));
            1
        });
        // SAFETY: the child is this one's own, and the terminal belongs to its session.
        let (is_set, group) = unsafe {
            setpgid(in_front.id(), in_front.id());
            (tcsetpgrp(own.as_raw_fd(), in_front.id()), tcgetpgrp(own.as_raw_fd()))
        };
        let is_right = is_set == 0 && group == in_front.id();
        same.write_all(b"ready").expect("the terminal");
        let ending = in_front.wait();
        if !is_right { 3 } else { i32::from(ending != Signal(INTERRUPT)) }
    });
    let mut ready = [0; 5];
    master.read_exact(&mut ready).expect("the login");
    master.write_all(&[3]).expect("a key");
    report.check_eq(login.wait(), Exit(0), "Ctrl-C ends the program in front, and not the login behind it");
}

fn read_some(file: &mut File) -> Vec<u8> {
    let mut bytes = [0; 256];
    let len = file.read(&mut bytes).expect("the terminal");
    bytes[..len].to_vec()
}

fn check_names(report: &mut Report) {
    let kinds = ["/dev/ptmx", "/dev/tty", "/dev/null"].map(|path| {
        std::fs::metadata(path).is_ok_and(|found| std::os::unix::fs::FileTypeExt::is_char_device(&found.file_type()))
    });
    report.check_eq(kinds, [true; 3], "the devices that programs open have a status");
}

fn check_lines(report: &mut Report) {
    const LEAST: usize = 17 + 6;
    const TIME: usize = 17 + 5;
    let (mut master, mut slave) = (0, 0);
    // SAFETY: as in `open_terminal`.
    let [mut master, mut slave] = unsafe {
        result(openpty(&mut master, &mut slave, null_mut(), null_mut(), null_mut())).expect("openpty");
        [File::from_raw_fd(master), File::from_raw_fd(slave)]
    };
    slave.write_all(b"a\nb\n").expect("two lines");
    report.check_eq(
        read_some(&mut master),
        b"a\r\nb\r\n".to_vec(),
        "each line that a program writes ends with a return",
    );
    master.write_all(b"one\rtwo\r").expect("two lines");
    report.check_eq(read_some(&mut slave), b"one\n".to_vec(), "the return key ends a line, and a read takes one line");
    report.check_eq(read_some(&mut slave), b"two\n".to_vec(), "...and the next read the next");
    report.check_eq(read_some(&mut master), b"one\r\ntwo\r\n".to_vec(), "both were shown");
    master.write_all(b"ab cd\x17ef\x7Fg\x16\x03\r").expect("keys");
    report.check_eq(read_some(&mut slave), b"ab eg\x03\n".to_vec(), "Ctrl-W, backspace and Ctrl-V work in a line");
    let shown = b"ab cd\x08 \x08\x08 \x08ef\x08 \x08g^\x08^C\r\n".to_vec();
    report.check_eq(read_some(&mut master), shown, "...and are shown as what they do");
    let mut settings = [0u32; 15];
    // SAFETY: the structure has the 60 bytes of glibc.
    unsafe {
        result(tcgetattr(slave.as_raw_fd(), &mut settings)).expect("tcgetattr");
        let before = settings;
        cfmakeraw(&mut settings);
        let mut bytes = settings.map(u32::to_ne_bytes);
        (bytes.as_flattened_mut()[LEAST], bytes.as_flattened_mut()[TIME]) = (0, 2);
        settings = bytes.map(u32::from_ne_bytes);
        result(tcsetattr(slave.as_raw_fd(), 0, &settings)).expect("tcsetattr");
        let mut now = [0; 15];
        result(tcgetattr(slave.as_raw_fd(), &mut now)).expect("tcgetattr");
        report.check(now[..9] == settings[..9] && now != before, "all settings read back as they were set");
    }
    let start = Instant::now();
    let is_empty = read_some(&mut slave).is_empty();
    let took = start.elapsed();
    let is_right = is_empty && took >= Duration::from_millis(150) && took < Duration::from_secs(2);
    report.check(is_right, format_args!("with VMIN 0 and VTIME 2 a read gives up after {took:?}"));
}

pub fn lxpty(_: &[String]) -> i32 {
    let mut report = Report::new("LXPTY");
    check_names(&mut report);
    check_lines(&mut report);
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
    check_without_terminal(&mut report);
    check_session(&mut report);
    report.finish()
}
