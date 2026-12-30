use std::ffi::{CString, c_int};
use std::fs::{File, OpenOptions, create_dir_all, remove_dir, remove_dir_all, write};
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;

use crate::linux::*;
use crate::report::Report;
use crate::waits::{raw_call, syscall};

const PLACE: &str = "/tmp/lxedges";
const ELOOP: i32 = 40;

fn call(number: i64, arguments: [usize; 4]) -> Result<i32, i32> {
    raw_call(number, arguments)
}

fn check_files(report: &mut Report) {
    const ADVISE: i64 = 221;
    const READ_IN_PARTS: i64 = 327;
    const LIST: i64 = 217;
    let path = format!("{PLACE}/file");
    write(&path, "0123").expect("a file");
    let file = File::open(&path).expect("the file");
    let number = file.as_raw_fd() as usize;
    let advice = [0_isize, -1].map(|len| call(ADVISE, [number, 0, len as usize, 0]));
    report.check_eq(advice, [Ok(0), Err(EINVAL)], "advice about less than nothing is refused");
    let mut room = [0_u8; 4];
    let part = [room.as_mut_ptr().addr(), room.len()];
    let read = [-1_isize, 1, -2].map(|at| {
        // SAFETY: the kernel writes into the room.
        let answer = unsafe { syscall(READ_IN_PARTS, number, &raw const part, 1_usize, at, 0_usize, 0_usize) };
        if answer < 0 { Err(last_error()) } else { Ok(answer) }
    });
    report.check_eq(read, [Ok(4), Ok(3), Err(EINVAL)], "preadv2 takes -1 for where the file is, and nothing below it");
    let directory = format!("{PLACE}/gone");
    create_dir_all(&directory).expect("a directory");
    let open = File::open(&directory).expect("the directory");
    remove_dir(&directory).expect("rmdir");
    let mut records = [0_u8; 512];
    let listed = call(LIST, [open.as_raw_fd() as usize, records.as_mut_ptr().addr(), records.len(), 0]);
    report.check_eq(listed, Err(ENOENT), "a directory that is removed has no list");
}

fn check_ways_to_open(report: &mut Report) {
    const OPEN: i64 = 437;
    let [no_magic, no_links] = [2_u64, 4];
    let file = File::open(format!("{PLACE}/file")).expect("the file");
    let link = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd())).expect("no zero");
    let open = |way: u64| {
        let how = [0_u64, 0, way];
        let number = call(OPEN, [usize::MAX, link.as_ptr().addr(), (&raw const how).addr(), 24])?;
        // SAFETY: nobody else has the new descriptor.
        drop(unsafe { OwnedFd::from_raw_fd(number) });
        Ok(())
    };
    let opened = [0, no_magic, no_links].map(open);
    report.check_eq(opened, [Ok(()), Err(ELOOP), Err(ELOOP)], "openat2 can refuse the links of /proc");
}

fn check_processes(report: &mut Report) {
    const OPEN_PROCESS: i64 = 434;
    const WAIT: i64 = 247;
    const BY_DESCRIPTOR: usize = 3;
    const ENDS: usize = 4;
    let (reader, writer) = std::io::pipe().expect("a pipe");
    let child = in_child(|| {
        close(writer.as_raw_fd());
        let mut byte = 0_u8;
        i32::from(raw_call(0, [reader.as_raw_fd() as usize, (&raw mut byte).addr(), 1, 0]) != Ok(0))
    });
    let number = call(OPEN_PROCESS, [child.0 as usize, O_NONBLOCK as usize, 0, 0]).expect("pidfd_open");
    let early = call(WAIT, [BY_DESCRIPTOR, number as usize, 0, ENDS]);
    report.check_eq(early, Err(EAGAIN), "a descriptor of a process that does not wait says so");
    drop(writer);
    report.check_eq(child.wait(), Ending::Exit(0), "...and the process ends");
    close(number);
    let wrong = call(OPEN_PROCESS, [std::process::id() as usize, 1, 0, 0]);
    report.check_eq(wrong, Err(EINVAL), "a flag that nobody knows is refused");
}

fn check_terminals(report: &mut Report) {
    const IOCTL: i64 = 16;
    const NO_OWN: i32 = 0o400;
    const ENOTTY: i32 = 25;
    let [size, get, set, peer, unlock, group] = [0x5413, 0x802C_542A, 0x402C_542B, 0x5441, 0x4004_5431, 0x5410];
    let master = OpenOptions::new().read(true).write(true).custom_flags(NO_OWN).open("/dev/ptmx").expect("/dev/ptmx");
    let ask = |request: usize, at: usize| call(IOCTL, [master.as_raw_fd() as usize, request, at, 0]);
    let mut rows_and_columns = [7_u16; 4];
    ask(size, rows_and_columns.as_mut_ptr().addr()).expect("TIOCGWINSZ");
    report.check_eq(rows_and_columns, [0; 4], "a new terminal has no size yet");
    let mut settings = [0_u32; 11];
    ask(get, settings.as_mut_ptr().addr()).expect("TCGETS2");
    report.check_eq([settings[9], settings[10]], [38_400; 2], "its speed is the usual one");
    const OTHER: u32 = 0o10_000;
    settings[2] = settings[2] & !0o10_017 & !(0o10_017 << 16) | OTHER | OTHER << 16;
    (settings[9], settings[10]) = (134, 50);
    ask(set, settings.as_ptr().addr()).expect("TCSETS2");
    let mut found = [0_u32; 11];
    ask(get, found.as_mut_ptr().addr()).expect("TCGETS2");
    report.check_eq([found[9], found[10]], [134, 50], "...until a program chooses others");
    let zero: c_int = 0;
    ask(unlock, (&raw const zero).addr()).expect("TIOCSPTLCK");
    let other = ask(peer, (O_CLOEXEC | NO_OWN | 2) as usize);
    report.check(other.is_ok(), format_args!("the master opens the other end: {other:?}"));
    let one: c_int = 1;
    report.check_eq(ask(group, (&raw const one).addr()), Err(ENOTTY), "only its own session can give it a group");
    other.into_iter().for_each(close);
}

fn check_streams(report: &mut Report) {
    const RECEIVE: i64 = 45;
    let server = TcpListener::bind("127.0.0.1:0").expect("a server");
    let mut client = TcpStream::connect(server.local_addr().expect("an address")).expect("connect");
    let (there, _) = server.accept().expect("accept");
    client.write_all(b"text").expect("write");
    let (mut room, mut address, mut len) = ([0_u8; 8], [0_u8; 16], 16_i32);
    // SAFETY: the kernel writes into the three places.
    let received = unsafe {
        syscall(RECEIVE, there.as_raw_fd(), room.as_mut_ptr(), room.len(), 0, address.as_mut_ptr(), &raw mut len)
    };
    report.check_eq((received, len), (4, 0), "a stream does not say from where each part comes");
}

fn check_controls(report: &mut Report) {
    const CONTROL: i64 = 157;
    let [ambient, timing, memory, guesses] = [47, 13, 34, 52];
    let ask = |option: usize, first: usize| call(CONTROL, [option, first, 0, 0]);
    report.check_eq([ask(ambient, 1), ask(timing, 0), ask(memory, 0)], [Ok(0), Ok(0), Ok(2)], "prctl tells the usual");
    report.check(ask(guesses, 0).is_ok(), "...and how the CPU may guess");
}

pub fn lxedges(_: &[String]) -> i32 {
    let mut report = Report::new("LXEDGES");
    _ = remove_dir_all(PLACE);
    create_dir_all(PLACE).expect(PLACE);
    check_files(&mut report);
    check_ways_to_open(&mut report);
    check_processes(&mut report);
    check_terminals(&mut report);
    check_streams(&mut report);
    check_controls(&mut report);
    remove_dir_all(PLACE).expect(PLACE);
    report.finish()
}
