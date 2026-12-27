use std::fs::File;
use std::io::{Write, pipe};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};

use super::sockets::{option, set_option};
use crate::linux::*;
use crate::report::Report;
use crate::signals::{Context, on_signal};
use crate::waits::{raw_call, syscall};

const CHANGE: i32 = 29;
const IOCTL: i64 = 16;
const SIGNAL_CHANGES: usize = 0x5452;
const SIGNALS_CHANGES: i32 = 0x2000;
const SET_OWNER: i32 = 8;
const OWNER: i32 = 9;

static SEEN: AtomicU32 = AtomicU32::new(0);

extern "C" fn count(_: i32, _: *mut u8, _: *mut Context) {
    SEEN.fetch_add(1, SeqCst);
}

fn check_signals(report: &mut Report) {
    on_signal(CHANGE, count);
    let own = std::process::id() as i32;
    let (one, mut other) = UnixStream::pair().expect("a pair of sockets");
    let number = one.as_raw_fd();
    let is_on = 1_i32;
    let answer = raw_call(IOCTL, [number as usize, SIGNAL_CHANGES, (&raw const is_on).addr(), 0]);
    report.check_eq(answer, Ok(0), "FIOASYNC of a socket");
    report.check_eq(
        control(number, F_GETFL, 0).map(|flags| flags & SIGNALS_CHANGES),
        Ok(SIGNALS_CHANGES),
        "...is seen",
    );
    other.write_all(b"a").expect("a byte");
    report.check_eq(SEEN.load(SeqCst), 0, "without an owner nobody gets a signal");
    let owner = control(number, SET_OWNER, own as usize).and_then(|_| control(number, OWNER, 0));
    report.check_eq(owner, Ok(own), "a descriptor has an owner");
    other.write_all(b"b").expect("a byte");
    report.check_eq(SEEN.load(SeqCst), 1, "...who gets a signal when there is something to read");
    control(number, F_SETFL, 0).expect("fcntl");
    other.write_all(b"c").expect("a byte");
    report.check_eq(SEEN.load(SeqCst), 1, "...until it is turned off");
    let (reader, mut writer) = pipe().expect("a pipe");
    control(reader.as_raw_fd(), SET_OWNER, own as usize).expect("fcntl");
    control(reader.as_raw_fd(), F_SETFL, SIGNALS_CHANGES as usize).expect("fcntl");
    writer.write_all(b"a").expect("a byte");
    report.check_eq(SEEN.load(SeqCst), 2, "a pipe signals, too");
}

fn check_listening(report: &mut Report) {
    const LISTEN: i64 = 50;
    const ACCEPT: i64 = 43;
    const SOCKET: &str = "/tmp/lxasync.sock";
    let server = TcpListener::bind("127.0.0.1:0").expect("a server");
    let again = raw_call(LISTEN, [server.as_raw_fd() as usize, 511, 0, 0]);
    report.check_eq(again, Ok(0), "a listening socket can get another length for its queue");
    _ = std::fs::remove_file(SOCKET);
    let server = UnixListener::bind(SOCKET).expect(SOCKET);
    let again = raw_call(LISTEN, [server.as_raw_fd() as usize, 511, 0, 0]);
    report.check_eq(again, Ok(0), "...a local one, too");
    let _client = UnixStream::connect(SOCKET).expect("a client");
    let (address, mut len) = ([0xFF_u8; 16], 16_u32);
    let place = (&raw const address).addr();
    let accepted = raw_call(ACCEPT, [server.as_raw_fd() as usize, place, (&raw mut len).addr(), 0]);
    // SAFETY: the kernel has written them.
    let (address, len) = unsafe { ((&raw const address).read_volatile(), (&raw const len).read_volatile()) };
    report.check_eq((len, &address[..2]), (2, &[1, 0][..]), "a client without a name still has a family");
    accepted.into_iter().for_each(close);
    std::fs::remove_file(SOCKET).expect(SOCKET);
}

fn check_watches(report: &mut Report) {
    const INOTIFY_INIT: i64 = 253;
    let number = raw_call(INOTIFY_INIT, [0; 4]);
    report.check(number.is_ok_and(|number| number > 2), "inotify_init without flags");
    number.into_iter().for_each(close);
}

fn check_ignored_file(report: &mut Report) {
    const MMAP: i64 = 9;
    let file = File::open("/").expect("/");
    let flags = PRIVATE | ANONYMOUS;
    // SAFETY: the kernel picks an unused place.
    let start = unsafe { syscall(MMAP, 0_usize, 4096_usize, READ, flags, file.as_raw_fd(), 0_usize) };
    report.check(start > 0, "mmap of anonymous memory ignores the descriptor");
}

fn check_copies(report: &mut Report) {
    const COPY_FILE_RANGE: i64 = 326;
    const LEN: usize = 100_000;
    const FROM: &str = "/tmp/lxasync.from";
    const TO: &str = "/tmp/lxasync.to";
    let content: Vec<u8> = (0..LEN).map(|at| (at % 251) as u8).collect();
    std::fs::write(FROM, &content).expect(FROM);
    let (from, to) = (File::open(FROM).expect(FROM), File::create(TO).expect(TO));
    let copy = |starts: [usize; 2], len: usize| {
        let [from, to] = [&from, &to].map(AsRawFd::as_raw_fd);
        // SAFETY: the kernel reads and writes the two offsets, which are alive.
        unsafe { syscall(COPY_FILE_RANGE, from, starts[0], to, starts[1], len, 0) }
    };
    report.check_eq(copy([0; 2], LEN * 2), LEN as i64, "copy_file_range copies up to the end of the file");
    report.check(std::fs::read(TO).expect(TO) == content, "...all of it");
    let starts = [1000_u64, 500];
    let copied = copy([(&raw const starts[0]).addr(), (&raw const starts[1]).addr()], 70_000);
    // SAFETY: the kernel has changed them.
    let after = unsafe { (&raw const starts).read_volatile() };
    report.check_eq((copied, after), (70_000, [71_000, 70_500]), "...or a part, whose offsets it moves");
    let found = std::fs::read(TO).expect(TO);
    report.check(found.len() == LEN && found[500..70_500] == content[1000..71_000], "...to where it belongs");
    [FROM, TO].into_iter().for_each(|path| std::fs::remove_file(path).expect(path));
}

fn check_places(report: &mut Report) {
    const LOW: usize = 0x10_8000;
    let low = Map::at(LOW, 4096, READ | WRITE, PRIVATE | ANONYMOUS | FIXED, None);
    report.check_eq(low.as_ref().map(Map::address), Ok(LOW), "memory at a low address");
    if let Ok(low) = low {
        low.set(0, 7_u8);
        report.check_eq(low.get::<u8>(0), 7, "...can be used");
    }
}

fn check_peers(report: &mut Report) {
    const TCP: i32 = 6;
    const SECONDS_UNTIL_CHECK: i32 = 4;
    let server = TcpListener::bind("127.0.0.1:0").expect("a server");
    let place = server.local_addr().expect("its address");
    let client = TcpStream::connect(place).expect("a client");
    report.check_eq(client.peer_addr().ok(), Some(place), "a client knows the address of its server");
    let before = option(&client, TCP, SECONDS_UNTIL_CHECK);
    set_option(&client, TCP, SECONDS_UNTIL_CHECK, 60).expect("setsockopt");
    let after = option(&client, TCP, SECONDS_UNTIL_CHECK);
    report.check_eq((before, after), (Ok(7200), Ok(60)), "TCP_KEEPIDLE is kept");
}

pub fn lxasync(_: &[String]) -> i32 {
    let mut report = Report::new("LXASYNC");
    check_signals(&mut report);
    check_listening(&mut report);
    check_watches(&mut report);
    check_ignored_file(&mut report);
    check_copies(&mut report);
    check_places(&mut report);
    check_peers(&mut report);
    report.finish()
}
