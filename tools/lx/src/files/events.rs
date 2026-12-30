use std::ffi::{c_int, c_void};
use std::fs::File;
use std::io::{Read, Write, pipe};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::thread::{scope, sleep};
use std::time::{Duration, Instant};

use crate::linux::*;
use crate::report::Report;
use crate::waits::*;

const EPERM: i32 = 1;
const ELOOP: i32 = 40;
const HANG_UP: u32 = 0x10;
const USER_1: i32 = 10;
const USER_2: i32 = 12;
const TRIES: usize = 51;
const SOON: Duration = Duration::from_micros(500);
const SHORT: Duration = Duration::from_millis(30);
/// Less than the time after which OS-DEV looks again although nothing told it to.
const TOLD: Duration = Duration::from_millis(500);

unsafe extern "C" {
    fn timerfd_create(clock: c_int, flags: c_int) -> c_int;
    fn timerfd_settime(timer: c_int, flags: c_int, new: *const [i64; 4], old: *mut [i64; 4]) -> c_int;
    fn signalfd(file: c_int, mask: *const [u64; 16], flags: c_int) -> c_int;
    fn sigprocmask(how: c_int, mask: *const [u64; 16], old: *mut [u64; 16]) -> c_int;
    fn sigqueue(process: c_int, signal: c_int, value: *mut c_void) -> c_int;
}

fn own(file: c_int) -> OwnedFd {
    // SAFETY: nobody else owns the new descriptor.
    unsafe { OwnedFd::from_raw_fd(result(file).expect("a descriptor")) }
}

fn new_timer() -> OwnedFd {
    // SAFETY: only numbers.
    own(unsafe { timerfd_create(MONOTONIC, O_NONBLOCK) })
}

fn set_timer(timer: &OwnedFd, first: Duration, interval: Duration) {
    let [interval, first] = [interval, first].map(|time| [time.as_secs() as i64, time.subsec_nanos().into()]);
    let times = [interval[0], interval[1], first[0], first[1]];
    // SAFETY: the kernel only reads the four numbers.
    result(unsafe { timerfd_settime(timer.as_raw_fd(), 0, &times, std::ptr::null_mut()) }).expect("timerfd_settime");
}

fn number_from(file: &impl AsRawFd) -> Result<u64, i32> {
    let mut bytes = [0; 8];
    read(file.as_raw_fd(), &mut bytes).map(|_| u64::from_ne_bytes(bytes))
}

fn write_number(file: &OwnedFd, number: u64) -> Result<(), i32> {
    let mut file = File::from(file.try_clone().expect("dup"));
    file.write_all(&number.to_ne_bytes()).map_err(|error| error.raw_os_error().unwrap_or(0))
}

fn usual(mut take: impl FnMut() -> Duration) -> Duration {
    let mut times: Vec<_> = (0..TRIES).map(|_| take()).collect();
    times.sort();
    times[TRIES / 2]
}

fn watch_of(file: RawFd) -> Watch {
    let watch = Watch::new().expect("epoll_create1");
    watch.add(file, POLL_IN, 7).expect("EPOLL_CTL_ADD");
    watch
}

fn check_speed(report: &mut Report) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a server");
    let mut client = TcpStream::connect(listener.local_addr().expect("its address")).expect("connect");
    let (mut server, _) = listener.accept().expect("accept");
    client.set_nodelay(true).expect("TCP_NODELAY");
    server.set_nodelay(true).expect("TCP_NODELAY");
    let watch = watch_of(client.as_raw_fd());
    let of_tcp = scope(|scope| {
        scope.spawn(|| {
            let mut byte = [0];
            while server.read(&mut byte).is_ok_and(|len| len > 0) {
                server.write_all(&byte).expect("write");
            }
        });
        let time = usual(|| {
            sleep(Duration::from_micros(200));
            let start = Instant::now();
            client.write_all(b"x").expect("write");
            watch.wait(None);
            client.read_exact(&mut [0]).expect("read");
            start.elapsed()
        });
        client.shutdown(std::net::Shutdown::Write).expect("shutdown");
        time
    });
    report.check(of_tcp < SOON, format_args!("epoll sees the answer over TCP after {of_tcp:?}"));
    const WAIT: Duration = Duration::from_micros(1500);
    let timer = new_timer();
    let watch = watch_of(timer.as_raw_fd());
    let of_timer = usual(|| {
        let start = Instant::now();
        set_timer(&timer, WAIT, Duration::ZERO);
        watch.wait(None);
        let late = start.elapsed().saturating_sub(WAIT);
        number_from(&timer).expect("a timer that is over");
        late
    });
    report.check(of_timer < SOON, format_args!("...and a timer {of_timer:?} after its time"));
}

fn next_event(watch: &Watch) -> Option<(u32, u32)> {
    const WAIT: i64 = 232;
    let mut event = [0_u32; 3];
    let count = raw_call(WAIT, [watch.file() as usize, event.as_mut_ptr().addr(), 1, 0]).expect("epoll_wait");
    (count == 1).then_some((event[0], event[1]))
}

fn check_turns(report: &mut Report) {
    const ENDED_BY_PEER: u32 = 0x2000;
    let watch = Watch::new().expect("epoll_create1");
    let pipes: Vec<_> = (0..3).map(|_| pipe().expect("a pipe")).collect();
    for (id, (reader, writer)) in pipes.iter().enumerate() {
        watch.add(reader.as_raw_fd(), POLL_IN, id as u64).expect("EPOLL_CTL_ADD");
        (&*writer).write_all(b"x").expect("write");
    }
    let mut seen: Vec<_> = (0..3).filter_map(|_| next_event(&watch)).map(|(_, id)| id).collect();
    seen.sort();
    report.check_eq(seen, vec![0, 1, 2], "who takes one event at a time hears of every file");
    let listener = TcpListener::bind("127.0.0.1:0").expect("a server");
    let client = TcpStream::connect(listener.local_addr().expect("its address")).expect("connect");
    let watch = Watch::new().expect("epoll_create1");
    watch.add(client.as_raw_fd(), ENDED_BY_PEER, 9).expect("EPOLL_CTL_ADD");
    client.shutdown(std::net::Shutdown::Read).expect("shutdown");
    report.check_eq(next_event(&watch), Some((ENDED_BY_PEER, 9)), "a connection that takes nothing any more says so");
}

fn check_timers(report: &mut Report) {
    let timer = new_timer();
    report.check_eq(number_from(&timer), Err(11), "a timer that nobody set has nothing to read");
    set_timer(&timer, Duration::from_millis(5), Duration::from_millis(5));
    sleep(Duration::from_millis(28));
    let count = number_from(&timer).unwrap_or(0);
    report.check((5..=12).contains(&count), format_args!("a timer counts how often it was over: {count}"));
    set_timer(&timer, Duration::from_secs(60), Duration::ZERO);
    let watch = watch_of(timer.as_raw_fd());
    let waited = scope(|scope| {
        scope.spawn(|| {
            sleep(SHORT);
            set_timer(&timer, Duration::from_nanos(1), Duration::ZERO);
        });
        let start = Instant::now();
        watch.wait(Some(5000));
        start.elapsed()
    });
    report.check(waited < TOLD, format_args!("setting it to an earlier time ends a wait for it: {waited:?}"));
}

fn check_signals(report: &mut Report) {
    const BLOCK: c_int = 0;
    let mask: [u64; 16] = std::array::from_fn(|at| if at == 0 { 1 << (USER_1 - 1) | 1 << (USER_2 - 1) } else { 0 });
    // SAFETY: the kernel only reads the mask.
    result(unsafe { sigprocmask(BLOCK, &mask, std::ptr::null_mut()) }).expect("sigprocmask");
    // SAFETY: as above.
    let file = own(unsafe { signalfd(-1, &mask, 0) });
    let watch = watch_of(file.as_raw_fd());
    let parent = std::process::id() as i32;
    let mut is_right = true;
    let start = Instant::now();
    for (signal, value) in [(USER_1, 0), (USER_2, 0x1234_5678_9ABC_usize)] {
        let child = in_child(|| {
            sleep(SHORT);
            // SAFETY: the parent reads this signal and has it blocked.
            i32::from(unsafe { sigqueue(parent, signal, std::ptr::without_provenance_mut(value)) } != 0)
        });
        let events = watch.wait(Some(5000));
        let mut record = [0; 128];
        let len = read(file.as_raw_fd(), &mut record);
        let word = |at: usize| i32::from_ne_bytes(record[at..at + 4].try_into().expect("4 bytes"));
        let found = u64::from_ne_bytes(record[48..56].try_into().expect("8 bytes"));
        let wanted = (Ok(128), signal, -1, child.id(), value as u64);
        is_right &= events.len() == 1 && (len, word(0), word(8), word(12), found) == wanted;
        child.wait();
    }
    report.check(is_right, "a file for signals tells who sent one, and with which value");
    report.check(start.elapsed() < TOLD, format_args!("...as soon as it comes: {:?}", start.elapsed()));
}

fn check_counters(report: &mut Report) {
    const EINVAL_OF_WRITE: Result<(), i32> = Err(EINVAL);
    let counter = event_file(0).expect("eventfd");
    report.check_eq(write_number(&counter, u64::MAX), EINVAL_OF_WRITE, "the largest number is no event");
    write_number(&counter, u64::MAX - 1).expect("write");
    let file = counter.as_raw_fd();
    report.check_eq(state_of(file, POLL_IN | POLL_OUT, 0), POLL_IN, "a full counter takes no more");
    let waited = scope(|scope| {
        scope.spawn(|| {
            sleep(SHORT);
            number_from(&counter).expect("read");
        });
        let start = Instant::now();
        assert_eq!(state_of(file, POLL_OUT, 5000), POLL_OUT);
        start.elapsed()
    });
    report.check(waited < TOLD, format_args!("...until someone reads it, which ends a wait: {waited:?}"));
}

fn check_sets(report: &mut Report) {
    let (reader, mut writer) = pipe().expect("a pipe");
    let inner = watch_of(reader.as_raw_fd());
    let outer = watch_of(inner.file());
    report.check_eq(outer.wait(Some(0)).len(), 0, "a set in a set is quiet while nothing is ready");
    writer.write_all(b"x").expect("write");
    let found = (outer.wait(Some(5000)).len(), state_of(inner.file(), POLL_IN, 0));
    report.check_eq(found, (1, POLL_IN), "...and ready when something in it is");
    report.check_eq(inner.add(outer.file(), POLL_IN, 0), Err(ELOOP), "a set cannot hold itself through another");
    let sets: Vec<_> = (0..20).map(|_| Watch::new().expect("epoll_create1")).collect();
    let refused = sets.windows(2).position(|pair| pair[0].add(pair[1].file(), POLL_IN, 0).is_err());
    report.check_eq(refused, Some(4), "at most five sets lie in each other, also when the outer ones come first");
    report.check_eq(inner.add(inner.file(), POLL_IN, 0), Err(EINVAL), "...or directly");
    let file = File::open("/proc/self/exe").expect("the program");
    report.check_eq(inner.add(file.as_raw_fd(), POLL_IN, 0), Err(EPERM), "a regular file cannot be watched");
    let (other, _other) = pipe().expect("a pipe");
    let number = other.as_raw_fd();
    inner.add(number, POLL_IN, 0).expect("EPOLL_CTL_ADD");
    drop(other);
    report.check_eq(inner.remove(number), Err(EBADF), "a closed one is EBADF");

    let empty = Watch::new().expect("epoll_create1");
    let waited = scope(|scope| {
        scope.spawn(|| {
            sleep(SHORT);
            empty.add(reader.as_raw_fd(), POLL_IN, 1).expect("EPOLL_CTL_ADD");
        });
        let start = Instant::now();
        assert_eq!(empty.wait(Some(5000)).len(), 1);
        start.elapsed()
    });
    report.check(waited < TOLD, format_args!("what is added to a set ends a wait for it: {waited:?}"));
}

fn time_until(report: &mut Report, what: &str, file: RawFd, wanted: u32, happens: impl FnOnce() + Send) {
    let (found, waited) = scope(|scope| {
        scope.spawn(|| {
            sleep(SHORT);
            happens();
        });
        let start = Instant::now();
        (state_of(file, POLL_IN, 5000), start.elapsed())
    });
    report.check(found & wanted != 0 && waited < TOLD, format_args!("{what} ends a wait: {found:#x} after {waited:?}"));
}

fn check_ends(report: &mut Report) {
    let (reader, writer) = pipe().expect("a pipe");
    time_until(report, "closing the other end of a pipe", reader.as_raw_fd(), HANG_UP, || drop(writer));
    let (one, other) = UnixStream::pair().expect("a pair");
    time_until(report, "closing the other end of a local socket", one.as_raw_fd(), HANG_UP, || drop(other));
    let child = in_child(|| {
        sleep(SHORT * 2);
        0
    });
    const PIDFD_OPEN: i64 = 434;
    let process = own(raw_call(PIDFD_OPEN, [child.id() as usize, 0, 0, 0]).expect("pidfd_open"));
    time_until(report, "the end of a process", process.as_raw_fd(), POLL_IN, || {});
    child.wait();
    let [one, other] = [0; 2].map(|_| UdpSocket::bind("127.0.0.1:0").expect("a socket"));
    let to = one.local_addr().expect("its address");
    time_until(report, "a datagram", one.as_raw_fd(), POLL_IN, || {
        other.send_to(b"x", to).expect("sendto");
    });
}

pub fn lxevents(_: &[String]) -> i32 {
    let mut report = Report::new("LXEVENTS");
    check_speed(&mut report);
    check_timers(&mut report);
    check_turns(&mut report);
    check_counters(&mut report);
    check_sets(&mut report);
    check_ends(&mut report);
    check_signals(&mut report);
    report.finish()
}
