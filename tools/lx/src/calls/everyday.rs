use std::fs::{File, OpenOptions, Permissions};
use std::io::{ErrorKind, Read, Write, pipe};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::time::Duration;

use super::FOLDER;
use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::report::Report;
use crate::waits::syscall;

unsafe extern "C" {
    fn mkfifo(path: *const std::ffi::c_char, mode: u32) -> i32;
    fn chown(path: *const std::ffi::c_char, user: u32, group: u32) -> i32;
    fn socket(family: i32, kind: i32, protocol: i32) -> i32;
    fn daemon(keeps_directory: i32, keeps_output: i32) -> i32;
    fn lchown(path: *const std::ffi::c_char, user: u32, group: u32) -> i32;
    fn utimensat(directory: i32, path: *const std::ffi::c_char, times: *const [i64; 2], flags: i32) -> i32;
    fn posix_fallocate(file: i32, offset: i64, len: i64) -> i32;
    fn fallocate(file: i32, mode: i32, offset: i64, len: i64) -> i32;
    fn flock(file: i32, operation: i32) -> i32;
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

fn check_capabilities(report: &mut Report) {
    const GET: i64 = 125;
    const SET: i64 = 126;
    const NEWEST: u32 = 0x2008_0522;
    let (mut head, mut sets) = ([NEWEST, 0_u32], [0_u32; 6]);
    // SAFETY: the third version writes six words.
    let answers = unsafe { [syscall(GET, &head, &mut sets), syscall(SET, &head, &sets)] };
    report.check_eq(answers, [0, 0], "a program can read its capabilities and set the same ones");
    head[0] = 1;
    // SAFETY: an unknown version only changes the head.
    let answer = unsafe { syscall(GET, &mut head, &mut sets) };
    report.check_eq((answer, last_error(), head[0]), (-1, EINVAL, NEWEST), "...and learns the newest version");
}

fn check_protocols(report: &mut Report) {
    const INTERNET: i32 = 2;
    const NOT_SUPPORTED: i32 = 93;
    let [stream, datagrams, tcp, udp] = [1, 2, 6, 17];
    // SAFETY: always sound.
    let refused = |kind, protocol| result(unsafe { socket(INTERNET, kind, protocol) }).err();
    let answers = [refused(stream, udp), refused(datagrams, tcp), refused(stream, 99), refused(datagrams, 99)];
    report.check_eq(answers, [Some(NOT_SUPPORTED); 4], "a socket is refused when its protocol does not fit");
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

fn check_link_itself(report: &mut Report) {
    let link = format!("{FOLDER}/to-nowhere");
    std::os::unix::fs::symlink("nowhere", &link).expect("symlink");
    // SAFETY: the path ends with a zero.
    let changed = unsafe { lchown(c(&link).as_ptr(), u32::MAX, u32::MAX) };
    let time = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let times = [[1_000_000_i64, 0]; 2];
    // SAFETY: as above, and the kernel reads two times.
    let timed = unsafe { utimensat(-100, c(&link).as_ptr(), times.as_ptr(), 0x100) };
    let modified = std::fs::symlink_metadata(&link).and_then(|status| status.modified()).ok();
    report.check_eq((changed, timed, modified), (0, 0, Some(time)), "a link has an owner and times of its own");
    std::fs::remove_file(&link).expect("unlink");
}

fn check_locks(report: &mut Report) {
    const WRITE: i16 = 1;
    const SET_LOCK: i32 = 6;
    const EXCLUSIVE_AT_ONCE: i32 = 2 | 4;
    let path = format!("{FOLDER}/lock");
    let open = || OpenOptions::new().create(true).append(true).open(&path).expect("open");
    let lock_range = |file: &File| {
        let whole = [WRITE, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        // SAFETY: the kernel reads one `struct flock`, which is 32 bytes.
        i32::from(unsafe { fcntl(file.as_raw_fd(), SET_LOCK, whole.as_ptr().expose_provenance()) } != 0)
    };
    // SAFETY: this call takes no memory.
    let lock_file = |file: &File| i32::from(unsafe { flock(file.as_raw_fd(), EXCLUSIVE_AT_ONCE) } != 0);

    let (first, second) = (open(), open());
    let own = lock_range(&first);
    let of_child = in_child(|| lock_range(&open())).wait();
    report.check_eq((own, of_child), (0, Exit(1)), "a range that a process has locked is taken");
    drop(second);
    report.check_eq(
        in_child(|| lock_range(&open())).wait(),
        Exit(0),
        "...until it closes the file, wherever it is open",
    );

    let of_child = in_child(|| lock_file(&first)).wait();
    let of_other = in_child(|| lock_file(&open())).wait();
    report.check_eq((of_child, of_other), (Exit(0), Exit(1)), "a lock that a child takes for its parent stays");
    drop(first);
    report.check_eq(in_child(|| lock_file(&open())).wait(), Exit(0), "...until nobody has that opening any more");
    std::fs::remove_file(&path).expect("unlink");
}

fn check_changes_through_descriptors(report: &mut Report) {
    let path = std::path::Path::new(FOLDER).join("behind-descriptor");
    let file = File::create(&path).expect("a file");
    let link = format!("/proc/self/fd/{}", file.as_raw_fd());
    let is_changed = std::fs::set_permissions(&link, Permissions::from_mode(0o640)).is_ok();
    let mode = std::fs::metadata(&path).map(|status| status.permissions().mode() & 0o777);
    report.check_eq((is_changed, mode.ok()), (true, Some(0o640)), "permissions change through /proc/self/fd");
    report.check(std::os::unix::fs::chown(&link, None, None).is_ok(), "...and so does the owner");
    std::fs::remove_file(path).expect("the file");
    let error = std::fs::read_link("/sys/class/nothing").err().map(|error| error.kind());
    report.check_eq(error, Some(ErrorKind::NotFound), "a link that is not there is missed in /sys, too");
}

/// The kinds in a listing spare a program a look at each file. The library asks for them only when they are missing.
fn check_kinds(report: &mut Report) {
    let directory = format!("{FOLDER}/kinds");
    std::fs::create_dir_all(format!("{directory}/a")).expect("a directory");
    std::fs::write(format!("{directory}/b"), "b").expect("a file");
    std::os::unix::fs::symlink("b", format!("{directory}/c")).expect("a link");
    let kinds = |path: &str| {
        let directory = File::open(path).expect("a directory");
        let mut records = vec![0u8; 1 << 17];
        // SAFETY: the kernel writes at most as much as there is room for.
        let len = unsafe { syscall(217, directory.as_raw_fd(), records.as_mut_ptr(), records.len()) };
        let mut found = Vec::new();
        let mut at = 0;
        while at < len.max(0) as usize {
            let size = usize::from(u16::from_ne_bytes([records[at + 16], records[at + 17]]));
            let name = records[at + 19..at + size].split(|&byte| byte == 0).next().unwrap_or_default();
            found.push((String::from_utf8_lossy(name).into_owned(), records[at + 18]));
            at += size;
        }
        found.retain(|(name, _)| !name.starts_with('.'));
        found.sort();
        found
    };
    let wanted = [("a", 4), ("b", 8), ("c", 10)].map(|(name, kind)| (name.to_string(), kind));
    report.check_eq(kinds(&directory), wanted.to_vec(), "a listing has the kind of each file");
    report.check(kinds("/dev").contains(&("null".into(), 2)), "...and of devices");
    std::fs::remove_dir_all(directory).expect("the directory");
}

fn check_devices(report: &mut Report) {
    let full = OpenOptions::new().write(true).open("/dev/full").and_then(|mut full| full.write(b"x"));
    report.check_eq(full.map_err(|error| error.kind()), Err(ErrorKind::StorageFull), "/dev/full has no room");
    let random = OpenOptions::new().write(true).open("/dev/urandom").and_then(|mut random| random.write(b"x"));
    report.check_eq(random.ok(), Some(1), "/dev/urandom takes what is written");
}

fn check_background(report: &mut Report) {
    const KEEPS_BOTH: i32 = 1;
    let numbers = ["null", "zero", "full"].map(|name| {
        let number = std::fs::metadata(format!("/dev/{name}")).map_or(0, |status| status.rdev());
        (number >> 8, number & 0xFF)
    });
    report.check_eq(numbers, [(1, 3), (1, 5), (1, 7)], "devices have the numbers that they have on Linux");
    // SAFETY: the child has one thread, and leaves right after the call.
    let ending = in_child(|| i32::from(unsafe { daemon(KEEPS_BOTH, 0) } != 0)).wait();
    report.check_eq(ending, Exit(0), "a program can go on in the background");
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

fn check_relative_paths(report: &mut Report) {
    let before = std::env::current_dir().expect("a directory");
    let own = format!("/proc/{}", std::process::id());
    let has = |path: &str, wanted: &str| {
        let entries = std::fs::read_dir(path).into_iter().flatten().flatten();
        entries.into_iter().any(|entry| entry.file_name() == *wanted)
    };
    for (directory, path, wanted) in [
        ("/proc", ".", "uptime"),
        ("/proc", "..", "tmp"),
        ("/dev", ".", "null"),
        ("/", "proc", "uptime"),
        ("/tmp", "../proc", "uptime"),
        ("/", "/proc/../proc/", "uptime"),
        (&own, ".", "stat"),
    ] {
        let is_there = std::env::set_current_dir(directory).is_ok();
        report.check(is_there && has(path, wanted), format_args!("{path} from {directory} has {wanted}"));
    }
    std::env::set_current_dir(before).expect("the directory before");
}

pub fn check(report: &mut Report) {
    check_relative_paths(report);
    check_descriptors(report);
    check_capabilities(report);
    check_protocols(report);
    check_named_pipe(report);
    check_files(report);
    check_link_itself(report);
    check_locks(report);
    check_changes_through_descriptors(report);
    check_kinds(report);
    check_devices(report);
    check_background(report);
    check_signals(report);
    check_process_files(report);
}
