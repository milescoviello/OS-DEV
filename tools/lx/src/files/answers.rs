use std::ffi::{c_int, c_void};
use std::fs::File;
use std::io::pipe;
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};

use super::sockets::tcp_without_waiting;
use crate::linux::{F_SETFL, O_NONBLOCK, control, last_error};
use crate::report::Report;
use crate::waits::{Wanted, poll};

const LOCAL: c_int = 1;
const PACKETS: c_int = 5;
const NAME: &str = "/tmp/lxanswers.socket";

unsafe extern "C" {
    fn getpeername(socket: c_int, name: *mut c_void, len: *mut u32) -> c_int;
    fn getsockname(socket: c_int, name: *mut c_void, len: *mut u32) -> c_int;
    fn accept4(socket: c_int, name: *mut c_void, len: *mut u32, flags: c_int) -> c_int;
    fn recv(socket: c_int, to: *mut c_void, len: usize, flags: c_int) -> isize;
    fn send(socket: c_int, from: *const c_void, len: usize, flags: c_int) -> isize;
    fn read(file: c_int, to: *mut c_void, len: usize) -> isize;
    fn write(file: c_int, from: *const c_void, len: usize) -> isize;
    fn listen(socket: c_int, most: c_int) -> c_int;
    fn shutdown(socket: c_int, how: c_int) -> c_int;
    fn getsockopt(socket: c_int, level: c_int, option: c_int, value: *mut c_void, len: *mut u32) -> c_int;
    fn socketpair(family: c_int, kind: c_int, protocol: c_int, ends: *mut [c_int; 2]) -> c_int;
    fn lseek(file: c_int, offset: i64, from: c_int) -> i64;
    fn fsync(file: c_int) -> c_int;
    fn ftruncate(file: c_int, len: i64) -> c_int;
}

type Open = (OwnedFd, Vec<OwnedFd>);

fn listener() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").expect("a server")
}

fn connected() -> (TcpStream, TcpStream, TcpListener) {
    let server = listener();
    let client = TcpStream::connect(server.local_addr().expect("getsockname")).expect("connect");
    (client, server.accept().expect("accept").0, server)
}

fn packets() -> Open {
    use std::os::fd::FromRawFd;
    let mut ends = [0; 2];
    // SAFETY: the kernel writes two new descriptors, which belong to nobody else.
    let [first, second] = unsafe {
        assert_eq!(socketpair(LOCAL, PACKETS, 0, &raw mut ends), 0);
        ends.map(|end| OwnedFd::from_raw_fd(end))
    };
    (first, vec![second])
}

fn local_without_peer() -> OwnedFd {
    let (first, second) = UnixStream::pair().expect("a pair");
    drop(second);
    first.into()
}

type Kind = (&'static str, fn() -> Open);

const KINDS: [Kind; 14] = [
    ("tcp", || (tcp_without_waiting(), vec![])),
    ("tcp-server", || (listener().into(), vec![])),
    ("tcp-client", || {
        let (client, accepted, server) = connected();
        (client.into(), vec![accepted.into(), server.into()])
    }),
    ("tcp-ended", || {
        let (client, accepted, server) = connected();
        drop(accepted);
        std::thread::sleep(std::time::Duration::from_millis(20));
        (client.into(), vec![server.into()])
    }),
    ("udp-bound", || (UdpSocket::bind("127.0.0.1:0").expect("a socket").into(), vec![])),
    ("udp-to", || {
        let socket = UdpSocket::bind("127.0.0.1:0").expect("a socket");
        socket.connect("127.0.0.1:9").expect("connect");
        (socket.into(), vec![])
    }),
    ("local-server", || {
        _ = std::fs::remove_file(NAME);
        (UnixListener::bind(NAME).expect(NAME).into(), vec![])
    }),
    ("local-pair", || {
        let (first, second) = UnixStream::pair().expect("a pair");
        (first.into(), vec![second.into()])
    }),
    ("local-ended", || (local_without_peer(), vec![])),
    ("local-datagram", || (UnixDatagram::unbound().expect("a socket").into(), vec![])),
    ("local-packets", packets),
    ("pipe-read", || {
        let (reader, writer) = pipe().expect("a pipe");
        (reader.into(), vec![writer.into()])
    }),
    ("pipe-ended", || (pipe().expect("a pipe").0.into(), vec![])),
    ("file", || (File::open("/proc/self/exe").expect("this program").into(), vec![])),
];

const FAMILY: (c_int, c_int) = (1, 39);
const OPTIONS: [(&str, (c_int, c_int)); 9] = [
    ("type", (1, 3)),
    ("error", (1, 4)),
    ("accepts", (1, 30)),
    ("protocol", (1, 38)),
    ("family", FAMILY),
    ("nodelay", (6, 1)),
    ("ttl", (0, 2)),
    ("unknown", (1, 999)),
    ("nolevel", (99, 1)),
];

fn told(answer: i64) -> String {
    if answer < 0 { format!("E{}", last_error()) } else { answer.to_string() }
}

/// None of these waits, and each kind is asked in a new socket, because some answers change it.
fn asked(open: fn() -> Open, ask: impl FnOnce(c_int) -> i64) -> String {
    let (socket, _others) = open();
    control(socket.as_raw_fd(), F_SETFL, O_NONBLOCK as usize).expect("F_SETFL");
    told(ask(socket.as_raw_fd()))
}

fn answers(open: fn() -> Open) -> Vec<String> {
    const NO_SIGNAL: c_int = 0x4000;
    const EVERYTHING: i16 = 0x1 | 0x4 | 0x2000;
    let (mut name, mut len) = ([0_u8; 128], 128_u32);
    let (name, len) = (name.as_mut_ptr().cast(), &raw mut len);
    let mut room = [0_u8; 8];
    let room: *mut c_void = room.as_mut_ptr().cast();
    // SAFETY: every pointer is to memory of the length that goes with it, and stays until the end of this function.
    let mut all = unsafe {
        vec![
            format!("peer {}", asked(open, |file| getpeername(file, name, len).into())),
            format!("own {}", asked(open, |file| getsockname(file, name, len).into())),
            format!(
                "accept {}",
                asked(open, |file| accept4(file, std::ptr::null_mut(), std::ptr::null_mut(), 0).into())
            ),
            format!("recv {}", asked(open, |file| recv(file, room, 8, 0) as i64)),
            format!("send {}", asked(open, |file| send(file, room, 1, NO_SIGNAL) as i64)),
            format!("read-nothing {}", asked(open, |file| read(file, room, 0) as i64)),
            format!("write-nothing {}", asked(open, |file| write(file, room, 0) as i64)),
            format!("listen {}", asked(open, |file| listen(file, 5).into())),
            format!("stop-reading {}", asked(open, |file| shutdown(file, 0).into())),
            format!("stop-writing {}", asked(open, |file| shutdown(file, 1).into())),
            format!("stop-nothing {}", asked(open, |file| shutdown(file, 9).into())),
            format!("seek {}", asked(open, |file| lseek(file, 0, 0))),
            format!("sync {}", asked(open, |file| fsync(file).into())),
            format!("cut {}", asked(open, |file| ftruncate(file, 0).into())),
        ]
    };
    all.push(asked(open, |file| {
        let mut wanted = [Wanted { file, wanted: EVERYTHING, found: 0 }];
        poll(&mut wanted, Some(0)).expect("poll");
        wanted[0].found.into()
    }));
    all.last_mut().expect("one").insert_str(0, "poll ");
    all.extend(OPTIONS.iter().map(|&(option, (level, number))| {
        let answer = asked(open, |file| {
            let (mut value, mut len) = (0_i32, 4_u32);
            // SAFETY: the kernel writes at most four bytes to the value.
            let answer = unsafe { getsockopt(file, level, number, (&raw mut value).cast(), &raw mut len) };
            if answer == 0 { value.into() } else { -1 }
        });
        format!("{option} {answer}")
    }));
    all
}

pub fn lxanswers(arguments: &[String]) -> i32 {
    let found = KINDS.map(|(kind, open)| format!("{kind}: {}", answers(open).join(", ")));
    _ = std::fs::remove_file(NAME);
    if arguments.first().is_some_and(|argument| argument == "show") {
        found.iter().for_each(|line| println!("{line}"));
        return 0;
    }
    let mut report = Report::new("LXANSWERS");
    let wanted = include_str!("answers.txt");
    report.check_eq(wanted.lines().count(), KINDS.len(), "Linux was asked about each kind");
    for (wanted, found) in wanted.lines().zip(&found) {
        let wrong: Vec<_> =
            wanted.split(", ").zip(found.split(", ")).filter(|(wanted, found)| wanted != found).collect();
        let kind = wanted.split(':').next().unwrap_or_default();
        report.check_eq(wrong, [], format_args!("{kind} answers like on Linux"));
    }
    report.finish()
}
