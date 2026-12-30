use std::fs::File;
use std::io::ErrorKind::{AddrInUse, BrokenPipe, WouldBlock};
use std::io::{Read, Write, pipe};
use std::net::{TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::{UnixListener, UnixStream};

use super::sockets::*;
use crate::linux::Ending::Signal;
use crate::linux::*;
use crate::report::Report;
use crate::signals::{IGNORE, PIPE, set_action};
use crate::waits::*;

unsafe extern "C" {
    fn pipe2(ends: *mut [RawFd; 2], flags: i32) -> i32;
    fn socketpair(family: i32, kind: i32, protocol: i32, ends: *mut [RawFd; 2]) -> i32;
    fn ioctl(file: RawFd, request: u64, argument: *mut u8) -> i32;
}

pub fn ends(is_socket: bool, flags: i32) -> [File; 2] {
    const STREAM: i32 = 1;
    if is_socket {
        return pair(STREAM | flags);
    }
    let mut ends = [0; 2];
    // SAFETY: the kernel writes two descriptors, which nobody else owns.
    unsafe {
        result(pipe2(&mut ends, flags)).expect("pipe2");
        ends.map(|end| File::from_raw_fd(end))
    }
}

pub fn pair(kind: i32) -> [File; 2] {
    const UNIX: i32 = 1;
    let mut ends = [0; 2];
    // SAFETY: the kernel writes two descriptors, which nobody else owns.
    unsafe {
        result(socketpair(UNIX, kind, 0, &mut ends)).expect("socketpair");
        ends.map(|end| File::from_raw_fd(end))
    }
}

fn check_empty_and_full(report: &mut Report, what: &str, [mut reader, mut writer]: [File; 2]) {
    let mut byte = [0];
    let error = reader.read(&mut byte).map_err(|error| error.kind());
    report.check_eq(error, Err(WouldBlock), format_args!("{what}: reading nothing is EAGAIN"));
    writer.write_all(b"123").expect("three bytes");
    let count = std::iter::from_fn(|| reader.read(&mut byte).ok()).count();
    report.check_eq(count, 3, format_args!("{what}: a loop that empties it ends"));
    let taken = std::iter::from_fn(|| writer.write(&[0; 4096]).ok()).count();
    report.check((1..100_000).contains(&taken), format_args!("{what}: writing to a full one is EAGAIN"));
    report.check_eq(state_of(writer.as_raw_fd(), POLL_OUT, 0), 0, format_args!("{what}: poll says that it is full"));
    while reader.read(&mut [0; 4096]).is_ok() {}
    report.check_eq(state_of(writer.as_raw_fd(), POLL_OUT, 0), POLL_OUT, format_args!("{what}: ...and that it is not"));
    drop(writer);
    report.check_eq(reader.read(&mut byte).ok(), Some(0), format_args!("{what}: without a writer it ends"));
}

fn check_size(report: &mut Report) {
    const GET: i32 = 1032;
    const SET: i32 = 1031;
    const WHOLE: usize = 4096;
    let [mut reader, mut writer] = ends(false, O_NONBLOCK);
    let number = writer.as_raw_fd();
    report.check_eq(control(number, GET, 0), Ok(65536), "a pipe has room for 64 KiB");
    report.check_eq(writer.write(&[7; 100_000]).ok(), Some(65536), "...which can be written before anyone reads");
    reader.read_exact(&mut [0; 1000]).expect("a part");
    let error = writer.write(&[7; WHOLE]).map_err(|error| error.kind());
    report.check_eq(error, Err(WouldBlock), "a page goes in only as a whole");
    report.check_eq(control(number, SET, WHOLE), Err(EBUSY), "a pipe does not shrink below what it holds");
    report.check_eq(control(number, SET, 200_000), Ok(262_144), "...but it grows");
    report.check_eq(writer.write(&[7; WHOLE]).ok(), Some(WHOLE), "...and takes more");
    report.check_eq(control(number, SET, 1 << 30), Err(EPERM), "...up to a limit");
}

pub fn lxnbpipe(_: &[String]) -> i32 {
    let mut report = Report::new("LXNBPIPE");
    check_size(&mut report);
    check_empty_and_full(&mut report, "a pipe", ends(false, O_NONBLOCK));
    let later = ends(false, 0);
    for end in &later {
        control(end.as_raw_fd(), F_SETFL, O_NONBLOCK as usize).expect("F_SETFL");
        let flags = control(end.as_raw_fd(), F_GETFL, 0).expect("F_GETFL");
        report.check(flags & O_NONBLOCK != 0, "fcntl sets O_NONBLOCK and gives it back");
    }
    check_empty_and_full(&mut report, "a pipe changed later", later);
    let pair = ends(true, O_NONBLOCK | O_CLOEXEC);
    let flags = pair.each_ref().map(|end| {
        let number = end.as_raw_fd();
        (control(number, F_GETFL, 0).is_ok_and(|flags| flags & O_NONBLOCK != 0), control(number, F_GETFD, 0))
    });
    report.check_eq(flags, [(true, Ok(1)); 2], "socketpair honours SOCK_NONBLOCK and SOCK_CLOEXEC");
    check_empty_and_full(&mut report, "a pair of sockets", pair);
    let (reader, mut writer) = pipe().expect("a pipe");
    drop(reader);
    let child = in_child(|| {
        set_action(PIPE, 0, 0, 0).expect("sigaction");
        i32::from(writer.write(b"x").is_err())
    });
    report.check_eq(child.wait(), Signal(PIPE), "writing to a pipe without a reader ends the program");
    set_action(PIPE, IGNORE, 0, 0).expect("sigaction");
    let error = writer.write(b"x").map_err(|error| error.kind());
    report.check_eq(error, Err(BrokenPipe), "...and is EPIPE when the signal is ignored");
    report.finish()
}

pub fn lxpollout(_: &[String]) -> i32 {
    let mut report = Report::new("LXPOLLOUT");
    let (mut full, reader) = UnixStream::pair().expect("a pair of sockets");
    full.set_nonblocking(true).expect("F_SETFL");
    while full.write(&[0; 4096]).is_ok() {}
    drop(reader);
    let state = state_of(full.as_raw_fd(), POLL_OUT, 0);
    report.check(state & POLL_OUT != 0, "a full socket whose other end is closed does not make a writer wait");
    let server = TcpListener::bind("127.0.0.1:0").expect("a server");
    let address = server.local_addr().expect("getsockname");
    let client = tcp_without_waiting();
    let watch = Watch::new().expect("epoll_create1");
    report.check_eq(connect(&client, address), Err(EINPROGRESS), "a connection starts in the background");
    watch.add(client.as_raw_fd(), POLL_IN | POLL_OUT | EDGE, 0).expect("epoll_ctl");
    report.check_eq(state_of(server.as_raw_fd(), POLL_IN, 5000), POLL_IN, "the server sees it");
    let (mut other, _) = server.accept().expect("accept");
    let becomes = |event: u32| watch.wait(Some(5000)).iter().any(|(events, _)| events & event != 0);
    report.check(becomes(POLL_OUT), "epoll says when it is made");
    report.check_eq(error_of(&client), 0, "...without an error");
    report.check(matches!(connect(&client, address), Ok(0) | Err(EISCONN)), "a second connect finds it made");
    let mut stream = TcpStream::from(client);
    stream.write_all(b"a").and_then(|()| other.read_exact(&mut [0])).expect("a byte");
    other.write_all(b"b").expect("a byte");
    report.check(becomes(POLL_IN), "epoll says that data came to a socket that stays writable");
    drop((server, other, stream));
    let client = tcp_without_waiting();
    let error = match connect(&client, address) {
        Err(EINPROGRESS) => {
            state_of(client.as_raw_fd(), POLL_OUT, 1000);
            error_of(&client)
        }
        other => other.expect_err("nobody listens"),
    };
    report.check_eq((error, error_of(&client)), (ECONNREFUSED, 0), "a free port refuses, and says so once");
    report.finish()
}

const COUNT_BYTES: u64 = 0x541B;

fn bytes_in(file: &impl AsRawFd) -> Result<i32, i32> {
    let mut count = -1;
    // SAFETY: the kernel writes one int.
    result(unsafe { ioctl(file.as_raw_fd(), COUNT_BYTES, (&raw mut count).cast()) }).map(|_| count)
}

fn set(file: &File, request: u64, mut value: i32) {
    // SAFETY: the kernel reads one int, or nothing.
    result(unsafe { ioctl(file.as_raw_fd(), request, (&raw mut value).cast()) }).expect("ioctl");
}

pub fn lxnread(_: &[String]) -> i32 {
    const PATH: &str = "/tmp/lxnread.dat";
    const SOCKET: &str = "/tmp/lxnread.sock";
    let mut report = Report::new("LXNREAD");
    let (mut one, mut other) = UnixStream::pair().expect("a pair of sockets");
    other.write_all(&[7; 142]).expect("142 bytes");
    let whole = bytes_in(&one);
    one.read_exact(&mut [0; 100]).expect("100 bytes");
    let rest = bytes_in(&one);
    one.read_exact(&mut [0; 42]).expect("42 bytes");
    report.check_eq([whole, rest, bytes_in(&one)], [Ok(142), Ok(42), Ok(0)], "FIONREAD of a socket");
    drop(other);
    report.check_eq(bytes_in(&one), Ok(0), "...whose other end is closed");
    let (reader, mut writer) = pipe().expect("a pipe");
    writer.write_all(b"hello pipe").expect("ten bytes");
    report.check_eq([bytes_in(&reader), bytes_in(&writer)], [Ok(10); 2], "...of both ends of a pipe");
    std::fs::write(PATH, "0123456789abcdefghij").expect(PATH);
    let mut file = File::open(PATH).expect(PATH);
    let start = bytes_in(&file);
    file.read_exact(&mut [0; 12]).expect("12 bytes");
    let middle = bytes_in(&file);
    file.read_exact(&mut [0; 8]).expect("8 bytes");
    report.check_eq([start, middle, bytes_in(&file)], [Ok(20), Ok(8), Ok(0)], "...of a file counts from its offset");
    let event: OwnedFd = event_file(1).expect("eventfd");
    report.check_eq(bytes_in(&event), Err(ENOTTY), "...of an eventfd is refused");
    report.check_eq(bytes_in(&File::open("/").expect("/")), Err(ENOTTY), "...of a directory, too");
    _ = std::fs::remove_file(SOCKET);
    let server = UnixListener::bind(SOCKET).expect(SOCKET);
    report.check_eq(bytes_in(&server), Err(EINVAL), "...and of a listening socket");
    let kind = std::fs::metadata(SOCKET).map(|data| data.file_type());
    report.check(kind.is_ok_and(|kind| kind.is_socket()), "its name is that of a socket");
    let again = UnixListener::bind(SOCKET).map_err(|error| error.kind()).err();
    report.check_eq(again, Some(AddrInUse), "...and cannot be taken twice");
    std::fs::remove_file(SOCKET).expect(SOCKET);
    let [closes, stays, waits] = [0x5451, 0x5450, 0x5421];
    let flags = |command| control(file.as_raw_fd(), command, 0).expect("fcntl");
    set(&file, closes, 0);
    let is_set = flags(F_GETFD);
    set(&file, stays, 0);
    report.check_eq((is_set, flags(F_GETFD)), (1, 0), "FIOCLEX and FIONCLEX change FD_CLOEXEC");
    set(&file, waits, 1);
    let is_set = flags(F_GETFL) & O_NONBLOCK;
    set(&file, waits, 0);
    report.check_eq((is_set, flags(F_GETFL) & O_NONBLOCK), (O_NONBLOCK, 0), "FIONBIO changes O_NONBLOCK");
    let number = file.as_raw_fd();
    drop(file);
    report.check_eq(bytes_in(&number), Err(EBADF), "FIONREAD of a closed descriptor");
    std::fs::remove_file(PATH).expect(PATH);
    report.finish()
}
