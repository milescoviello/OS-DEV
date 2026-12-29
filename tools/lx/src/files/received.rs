use std::ffi::{c_int, c_void};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::thread::{scope, sleep};
use std::time::{Duration, Instant};

use crate::linux::*;
use crate::report::Report;
use crate::signals::{ALARM, WITH_CONTEXT, count, set_action};

const PEEKS: c_int = 2;
const WHOLE_LENGTH: c_int = 0x20;
const WAITS_FOR_ALL: c_int = 0x100;
const ASKS_FOR_ERRORS: c_int = 0x2000;

const SHORT: Duration = Duration::from_millis(150);

unsafe extern "C" {
    fn recv(socket: c_int, to: *mut c_void, len: usize, flags: c_int) -> isize;
    fn alarm(seconds: u32) -> u32;
}

fn receive(socket: &impl AsRawFd, room: &mut [u8], flags: c_int) -> Result<usize, i32> {
    // SAFETY: the kernel writes at most as much as fits.
    let len = unsafe { recv(socket.as_raw_fd(), room.as_mut_ptr().cast(), room.len(), flags) };
    usize::try_from(len).map_err(|_| last_error())
}

fn tcp_pair() -> [TcpStream; 2] {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a server");
    let client = TcpStream::connect(listener.local_addr().expect("its address")).expect("connect");
    [client, listener.accept().expect("accept").0]
}

fn udp_pair() -> [UdpSocket; 2] {
    let [one, other] = [0; 2].map(|_| UdpSocket::bind("127.0.0.1:0").expect("a socket"));
    one.connect(other.local_addr().expect("its address")).expect("connect");
    [one, other]
}

fn ends_after(wait: Duration, run: impl FnOnce() -> Option<ErrorKind>) -> Result<(), String> {
    let start = Instant::now();
    let error = run();
    let spent = start.elapsed();
    let is_right = error == Some(ErrorKind::WouldBlock) && (wait..wait * 6).contains(&spent);
    if is_right { Ok(()) } else { Err(format!("{error:?} after {spent:?}")) }
}

fn check_stream(report: &mut Report, name: &str, mut from: impl Write + Send, mut to: impl Read + AsRawFd) {
    let mut room = [0; 20];
    from.write_all(b"hello world").expect("write");
    let looks = [5, 20].map(|len| receive(&to, &mut room[..len], PEEKS));
    report.check(
        looks == [Ok(5), Ok(11)] && room.starts_with(b"hello world"),
        format_args!("{name}: a look takes nothing"),
    );
    to.read_exact(&mut room[..11]).expect("read");
    let is_whole = scope(|scope| {
        scope.spawn(|| {
            for part in [&b"one "[..], b"two ", b"three"] {
                sleep(Duration::from_millis(30));
                from.write_all(part).expect("write");
            }
        });
        receive(&to, &mut room[..13], WAITS_FOR_ALL) == Ok(13) && room.starts_with(b"one two three")
    });
    report.check(is_whole, "...and MSG_WAITALL waits for everything");
}

fn check_limits(report: &mut Report) {
    let (mut local, _local) = UnixStream::pair().expect("a pair");
    let ([mut tcp, _tcp], [udp, _udp]) = (tcp_pair(), udp_pair());
    local.set_read_timeout(Some(SHORT)).expect("SO_RCVTIMEO");
    tcp.set_read_timeout(Some(SHORT)).expect("SO_RCVTIMEO");
    udp.set_read_timeout(Some(SHORT)).expect("SO_RCVTIMEO");
    let limit = local.read_timeout().ok().flatten().unwrap_or_default();
    report.check(
        (SHORT..SHORT + Duration::from_millis(10)).contains(&limit),
        "SO_RCVTIMEO reads back, in steps of the clock",
    );
    let mut room = [0; 8];
    let ended = [
        ends_after(SHORT, || local.read(&mut room).err().map(|error| error.kind())),
        ends_after(SHORT, || tcp.read(&mut room).err().map(|error| error.kind())),
        ends_after(SHORT, || udp.recv(&mut room).err().map(|error| error.kind())),
    ];
    report.check_eq(ended, [Ok(()), Ok(()), Ok(())], "...and ends a read of a local, a TCP and a UDP socket");
    local.set_write_timeout(Some(SHORT)).expect("SO_SNDTIMEO");
    let is_ended = ends_after(SHORT, || {
        std::iter::repeat_with(|| local.write(&[0; 4096])).find_map(|sent| sent.err()).map(|error| error.kind())
    });
    report.check_eq(is_ended, Ok(()), "...and SO_SNDTIMEO a write that finds no room");
}

fn check_datagrams(report: &mut Report) {
    const LONG: Duration = Duration::from_millis(2300);
    let [one, other] = udp_pair();
    one.send(b"0123456789").expect("send");
    let mut room = [0; 4];
    let found = [PEEKS | WHOLE_LENGTH, WHOLE_LENGTH].map(|flags| receive(&other, &mut room, flags));
    report.check(found == [Ok(10); 2] && room == *b"0123", "a datagram that is cut tells its length, also to a look");
    let len = scope(|scope| {
        scope.spawn(|| {
            sleep(LONG);
            one.send(b"late").expect("send");
        });
        other.recv(&mut room)
    });
    report.check_eq(len.ok(), Some(4), "a read of a datagram waits as long as it takes");
}

fn check_errors(report: &mut Report) {
    const EAGAIN: i32 = 11;
    let ([one, other], [client, mut server]) = (udp_pair(), tcp_pair());
    one.send(b"answer").expect("send");
    server.write_all(b"answer").expect("write");
    let mut room = [0; 8];
    let errors = [other.as_raw_fd(), client.as_raw_fd()].map(|socket| receive(&socket, &mut room, ASKS_FOR_ERRORS));
    report.check_eq(errors, [Err(EAGAIN); 2], "MSG_ERRQUEUE finds no errors, and does not wait for one");
    let answers = [other.as_raw_fd(), client.as_raw_fd()].map(|socket| receive(&socket, &mut room, 0));
    report.check_eq(answers, [Ok(6); 2], "...and leaves what has arrived");
}

fn check_large_datagrams(report: &mut Report) {
    const LARGEST: usize = 65_507;
    const EMSGSIZE: i32 = 90;
    let [one, other] = udp_pair();
    other.set_read_timeout(Some(Duration::from_secs(5))).expect("SO_RCVTIMEO");
    let mut room = vec![0; LARGEST + 1];
    let is_right = [1472, 1473, 9000, LARGEST].into_iter().all(|len| {
        let data: Vec<u8> = (0..len).map(|at| (at * 31) as u8).collect();
        one.send(&data).ok() == Some(len) && other.recv(&mut room).ok() == Some(len) && room[..len] == data
    });
    report.check(is_right, "datagrams of up to 65507 bytes arrive whole");
    let error = one.send(&room).expect_err("too long").raw_os_error();
    report.check_eq(error, Some(EMSGSIZE), "...and longer ones are refused");
}

fn check_signal(report: &mut Report) {
    let ([mut tcp, _tcp], [udp, _udp]) = (tcp_pair(), udp_pair());
    set_action(ALARM, count as *const () as usize, WITH_CONTEXT, 0).expect("SIGALRM");
    let mut room = [0; 4];
    let mut ends = |run: &mut dyn FnMut(&mut [u8]) -> std::io::Result<usize>| {
        // SAFETY: the signal has a handler.
        unsafe { alarm(1) };
        let start = Instant::now();
        let error = run(&mut room).err().map(|error| error.kind());
        error == Some(ErrorKind::Interrupted) && start.elapsed() < Duration::from_secs(3)
    };
    let ended = [ends(&mut |room| tcp.read(room)), ends(&mut |room| udp.recv(room))];
    report.check_eq(ended, [true; 2], "a signal ends a read of a TCP and of a UDP socket");
}

pub fn lxrecv(_: &[String]) -> i32 {
    let mut report = Report::new("LXRECV");
    let (from, to) = UnixStream::pair().expect("a pair");
    check_stream(&mut report, "a local socket", from, to);
    let [from, to] = tcp_pair();
    check_stream(&mut report, "a TCP socket", from, to);
    let [to, from] = tcp_pair();
    check_stream(&mut report, "a TCP socket the other way", from, to);
    check_limits(&mut report);
    check_datagrams(&mut report);
    check_errors(&mut report);
    check_large_datagrams(&mut report);
    check_signal(&mut report);
    report.finish()
}
