use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write, pipe};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::time::Duration;

use super::FOLDER;
use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::report::Report;

unsafe extern "C" {
    fn mkfifo(path: *const std::ffi::c_char, mode: u32) -> i32;
    fn chown(path: *const std::ffi::c_char, user: u32, group: u32) -> i32;
    fn posix_fallocate(file: i32, offset: i64, len: i64) -> i32;
    fn fallocate(file: i32, mode: i32, offset: i64, len: i64) -> i32;
    fn signalfd(file: i32, mask: *const [u64; 16], flags: i32) -> i32;
    fn sigprocmask(how: i32, mask: *const [u64; 16], before: *mut [u64; 16]) -> i32;
}

fn c(path: &str) -> std::ffi::CString {
    std::ffi::CString::new(path).expect("a path without zeros")
}

fn check_descriptors(report: &mut Report) {
    let (reader, mut writer) = pipe().expect("a pipe");
    writer.write_all(b"through").expect("write");
    drop(writer);
    let text = std::fs::read(format!("/dev/fd/{}", reader.as_raw_fd()));
    report.check_eq(text.ok().as_deref(), Some(&b"through"[..]), "a pipe can be opened through /dev/fd");
    let numbers = std::fs::read_dir("/proc/self/fd").expect("/proc/self/fd").flatten();
    let own = reader.as_raw_fd().to_string();
    report.check(numbers.into_iter().any(|entry| entry.file_name() == *own), "/proc/self/fd lists it");
}

fn check_named_pipe(report: &mut Report) {
    let path = format!("{FOLDER}/pipe");
    // SAFETY: the path ends with a zero.
    let made = result(unsafe { mkfifo(c(&path).as_ptr(), 0o600) });
    let is_pipe = std::fs::symlink_metadata(&path).is_ok_and(|status| status.file_type().is_fifo());
    report.check_eq((made.is_ok(), is_pipe), (true, true), "mkfifo makes a named pipe");
    for round in ["first", "second"] {
        let child = in_child(|| {
            std::thread::sleep(Duration::from_millis(50));
            i32::from(std::fs::write(&path, round).is_err())
        });
        let text = std::fs::read_to_string(&path).ok();
        let expected = (Some(round), Exit(0));
        report.check_eq((text.as_deref(), child.wait()), expected, "...whose reader waits for the writer");
    }
    std::fs::remove_file(&path).expect("unlink");
}

fn check_files(report: &mut Report) {
    const HOLE: u64 = 40 << 20;
    const ROOM: i64 = 1 << 20;
    let path = format!("{FOLDER}/sparse");
    let file = File::create(&path).expect("create");
    file.set_len(HOLE).expect("ftruncate");
    let blocks = || file.metadata().map_or(0, |status| status.blocks());
    let before = blocks();
    // SAFETY: neither call takes memory.
    let done = unsafe { (fallocate(file.as_raw_fd(), 0, 0, ROOM), posix_fallocate(file.as_raw_fd(), 0, ROOM)) };
    report.check(before < 100, format_args!("a file of holes takes no room: {before} sectors"));
    report.check(done == (0, 0) && blocks() >= ROOM as u64 / 512, "fallocate gives it some");
    if std::env::var_os("USER").is_none_or(|user| user == "root") {
        // SAFETY: the path ends with a zero.
        unsafe { chown(c(&path).as_ptr(), 12, 34) };
        let owners = file.metadata().map(|status| (status.uid(), status.gid()));
        report.check_eq(owners.ok(), Some((12, 34)), "a file has the owners that it was given");
    }
    std::fs::remove_file(&path).expect("unlink");
}

fn check_devices(report: &mut Report) {
    let full = OpenOptions::new().write(true).open("/dev/full").and_then(|mut full| full.write(b"x"));
    report.check_eq(full.map_err(|error| error.kind()), Err(ErrorKind::StorageFull), "/dev/full has no room");
    let random = OpenOptions::new().write(true).open("/dev/urandom").and_then(|mut random| random.write(b"x"));
    report.check_eq(random.ok(), Some(1), "/dev/urandom takes what is written");
}

fn check_signals(report: &mut Report) {
    const CHILD: usize = 17;
    const BLOCK: i32 = 0;
    const EXITED: i32 = 1;
    let mut mask = [0; 16];
    mask[0] = 1 << (CHILD - 1);
    let mut before = [0; 16];
    // SAFETY: both calls only use the masks.
    let file = unsafe {
        sigprocmask(BLOCK, &mask, &mut before);
        signalfd(-1, &mask, 0)
    };
    let child = in_child(|| 6);
    let mut record = [0; 128];
    // SAFETY: the descriptor is new, and the file owns it from here on.
    let len = unsafe { <File as std::os::fd::FromRawFd>::from_raw_fd(file) }.read(&mut record);
    let field = |at: usize| i32::from_ne_bytes([record[at], record[at + 1], record[at + 2], record[at + 3]]);
    report.check_eq(
        (len.ok(), field(0), field(8), field(40)),
        (Some(128), CHILD as i32, EXITED, 6),
        "a signal can be read, with the result of the child",
    );
    report.check_eq(child.wait(), Exit(6), "...and the child is still there to be waited for");
    // SAFETY: as above.
    unsafe { sigprocmask(2, &before, std::ptr::null_mut()) };
}

fn check_process_files(report: &mut Report) {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let status = read("/proc/self/status");
    let field = |name: &str| status.lines().find_map(|line| line.strip_prefix(name)).map(str::trim);
    let own = std::process::id().to_string();
    report.check_eq((field("Pid:"), field("Threads:")), (Some(&*own), Some("1")), "/proc/self/status has its fields");
    let is_short = |name: &str| !name.is_empty() && name.len() <= 15 && !name.contains('/');
    report.check(field("Name:").is_some_and(is_short), "...and a short name");
    let statistics = read("/proc/self/stat");
    let after_name = statistics.rsplit(") ").next().unwrap_or_default().split(' ').count();
    report.check(after_name >= 50, format_args!("/proc/self/stat has all of its {after_name} fields"));
    let processors = read("/proc/cpuinfo").lines().filter(|line| line.starts_with("processor\t")).count();
    let count = std::thread::available_parallelism().map_or(0, usize::from);
    report.check(processors >= count, "/proc/cpuinfo has every processor");
}

pub fn check(report: &mut Report) {
    check_descriptors(report);
    check_named_pipe(report);
    check_files(report);
    check_devices(report);
    check_signals(report);
    check_process_files(report);
}
