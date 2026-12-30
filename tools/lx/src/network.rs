use std::collections::BTreeSet;
use std::ffi::{CString, c_char, c_int};
use std::fs::File;
use std::io::ErrorKind::{BrokenPipe, ConnectionReset, NotConnected, WouldBlock};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::fd::{AsRawFd, FromRawFd};
use std::sync::{Barrier, Mutex};
use std::thread::{scope, sleep, spawn};
use std::time::{Duration, Instant};

use crate::files::{ECONNREFUSED, EINPROGRESS, GENERAL, connect, set_linger, set_option, tcp_without_waiting};
use crate::linux::{ENODEV, result};
use crate::report::Report;
use crate::waits::{POLL_IN, POLL_OUT, state_of};

const NAME: &str = "example.com";
const WAIT_MS: i32 = 5000;

/// A connected socket without data goes nowhere, so this address is never asked.
const ELSEWHERE: &str = "192.0.2.1:53";

fn connected() -> (UdpSocket, u16) {
    let socket = UdpSocket::bind("0.0.0.0:0").expect("a socket");
    socket.connect(ELSEWHERE).expect("connect");
    let port = socket.local_addr().expect("getsockname").port();
    (socket, port)
}

pub fn lxport(_: &[String]) -> i32 {
    const THREADS: usize = 12;
    const EACH: usize = 40;
    const ROUNDS: usize = 400;
    let mut report = Report::new("LXPORT");
    let open = Mutex::new(Vec::new());
    scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| (0..EACH).for_each(|_| open.lock().expect("the lock").push(connected())));
        }
    });
    let ports: BTreeSet<u16> = open.into_inner().expect("the lock").iter().map(|(_, port)| *port).collect();
    report.check(ports.len() == THREADS * EACH && !ports.contains(&0), "480 open sockets have 480 ports");
    let (together, now) = (Barrier::new(THREADS), Mutex::new(BTreeSet::new()));
    let doubled = Mutex::new(0);
    scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                for _ in 0..ROUNDS {
                    together.wait();
                    let (_socket, port) = connected();
                    now.lock().expect("the lock").insert(port);
                    if together.wait().is_leader() {
                        let ports = std::mem::take(&mut *now.lock().expect("the lock"));
                        *doubled.lock().expect("the lock") += THREADS - ports.len();
                    }
                    together.wait();
                }
            });
        }
    });
    report.check_eq(doubled.into_inner().ok(), Some(0), "sockets opened at the same moment never share a port");
    report.finish()
}

fn check_many(report: &mut Report) {
    let server = TcpListener::bind("127.0.0.1:0").expect("a server");
    let address = server.local_addr().expect("getsockname");
    let start = Instant::now();
    let short = (0..600).filter(|_| TcpStream::connect(address).is_ok() && server.accept().is_ok()).count();
    report.check(
        short == 600 && start.elapsed() < Duration::from_secs(4),
        format_args!("600 short connections: {short}"),
    );
    let start = Instant::now();
    let waiting: Vec<_> = (0..120).filter_map(|_| TcpStream::connect(address).ok()).collect();
    let is_soon = start.elapsed() < Duration::from_secs(1);
    report.check_eq((waiting.len(), is_soon), (120, true), "120 connect before the server accepts one");
}

fn left_by_server(address: SocketAddr, server: &TcpListener, has_read: bool) -> TcpStream {
    let mut client = TcpStream::connect(address).expect("connect");
    let (mut stream, _) = server.accept().expect("accept");
    client.write_all(b"question").expect("write");
    if has_read {
        stream.read_exact(&mut [0; 8]).expect("read");
    } else {
        stream.peek(&mut [0; 8]).expect("recv");
    }
    drop(stream);
    sleep(Duration::from_millis(20));
    client
}

fn check_small_rooms(report: &mut Report) {
    const TO_SEND: c_int = 7;
    const TO_RECEIVE: c_int = 8;
    const MOST_TAKEN: usize = 200 << 10;
    let server = TcpListener::bind("127.0.0.1:0").expect("a server");
    set_option(&server, GENERAL, TO_RECEIVE, 4096).expect("SO_RCVBUF");
    let mut client = TcpStream::connect(server.local_addr().expect("getsockname")).expect("connect");
    let (_reads_nothing, _) = server.accept().expect("accept");
    set_option(&client, GENERAL, TO_SEND, 4096).expect("SO_SNDBUF");
    client.set_nonblocking(true).expect("F_SETFL");
    let start = Instant::now();
    let mut taken = 0;
    while start.elapsed() < Duration::from_millis(200) {
        taken += client.write(&[7; 4096]).unwrap_or(0);
    }
    report.check((1..MOST_TAKEN).contains(&taken), format_args!("small rooms on both ends take only {taken} bytes"));
}

fn check_refusal(report: &mut Report) {
    let free = TcpListener::bind("127.0.0.1:0").and_then(|listener| listener.local_addr()).expect("a port");
    let socket = tcp_without_waiting();
    let started = connect(&socket, free).err();
    let mut client = TcpStream::from(socket);
    let error = |client: &TcpStream| client.take_error().expect("SO_ERROR").and_then(|error| error.raw_os_error());
    let refused = if started == Some(EINPROGRESS) {
        state_of(client.as_raw_fd(), POLL_OUT, 1000);
        error(&client)
    } else {
        started
    };
    report.check_eq(refused, Some(ECONNREFUSED), "a connection to a port that nobody listens on says why it failed");
    let after = (error(&client), client.write(b"more").map_err(|error| error.kind()));
    report.check_eq(after, (None, Err(BrokenPipe)), "...once, and nothing can be written to it");
}

fn check_resets(report: &mut Report, address: SocketAddr, server: &TcpListener) {
    const GONE: u32 = 0x18;
    let number = |result: std::io::Result<usize>| result.map_err(|error| error.kind());
    let mut client = left_by_server(address, server, false);
    let state = state_of(client.as_raw_fd(), POLL_IN, 0) & (GONE | POLL_IN);
    report.check_eq(state, GONE | POLL_IN, "poll tells of a connection that the other end closed without reading");
    let found = [(); 3].map(|()| number(client.write(b"more")));
    report.check_eq(found, [Err(ConnectionReset), Err(BrokenPipe), Err(BrokenPipe)], "...and writing does so once");
    let mut client = left_by_server(address, server, false);
    let found = [(); 2].map(|()| number(client.read(&mut [0; 8])));
    report.check_eq(found, [Err(ConnectionReset), Ok(0)], "...and reading");
    let client = left_by_server(address, server, false);
    let found = [(); 2].map(|()| client.take_error().expect("SO_ERROR").map(|error| error.kind()));
    report.check_eq(found, [Some(ConnectionReset), None], "...and SO_ERROR");
    check_refusal(report);
    let mut client = TcpStream::connect(address).expect("connect");
    let (stream, _) = server.accept().expect("accept");
    set_linger(&stream, [1, 0]).expect("SO_LINGER");
    drop(stream);
    sleep(Duration::from_millis(20));
    let found = number(client.read(&mut [0; 8]));
    report.check_eq(found, Err(ConnectionReset), "a server that lingers for no time resets the connection");
    let mut client = left_by_server(address, server, true);
    let found = [(); 2].map(|()| {
        let written = number(client.write(b"more"));
        sleep(Duration::from_millis(20));
        written
    });
    report.check_eq(found, [Ok(4), Err(BrokenPipe)], "the first data after the other end closed finds nobody");
    let after = (number(client.read(&mut [0; 8])), client.peer_addr().map_err(|error| error.kind()));
    report.check_eq(after, (Ok(0), Err(NotConnected)), "...and the socket has no other end any more");
}

/// Everything one end sends arrives before its end, and the other way stays open.
pub fn lxtcp(_: &[String]) -> i32 {
    const LEN: usize = 16 << 20;
    let mut report = Report::new("LXTCP");
    let server = TcpListener::bind("127.0.0.1:0").expect("a server");
    let address = server.local_addr().expect("getsockname");
    let start = Instant::now();
    let served = spawn(move || {
        let (mut stream, _) = server.accept()?;
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes)?;
        stream.write_all(b"thanks")?;
        std::io::Result::Ok((bytes, server))
    });
    let mut client = TcpStream::connect(address).expect("connect");
    let bytes: Vec<u8> = (0..LEN).map(|at| (at ^ at >> 8 ^ at >> 16) as u8).collect();
    client.write_all(&bytes).and_then(|()| client.shutdown(Shutdown::Write)).expect("16 MiB");
    let mut answer = Vec::new();
    let is_answered = client.read_to_end(&mut answer).is_ok() && answer == b"thanks";
    report.check(is_answered, "after shutdown(SHUT_WR) the other end reads to the end and still answers");
    let (received, server) = served.join().expect("the server").expect("a request");
    report.check(received == bytes, "16 MiB arrive as they were sent");
    report.check(start.elapsed() < Duration::from_secs(2), format_args!("...in {:?}", start.elapsed()));
    let error = client.write(b"more").map_err(|error| error.kind()).err();
    report.check_eq(error, Some(BrokenPipe), "writing after the shutdown is EPIPE");
    let mut client = TcpStream::connect(address).expect("connect");
    let (silent, from) = server.accept().expect("accept");
    let ends = [client.local_addr().ok(), silent.peer_addr().ok(), Some(from)];
    report.check(ends.iter().all(|end| *end == ends[0]), format_args!("both ends call the client the same: {ends:?}"));
    report.check_eq(silent.local_addr().ok(), Some(address), "...and the server");
    client.set_nonblocking(true).expect("F_SETFL");
    let start = Instant::now();
    let error = std::iter::repeat_with(|| client.write(&bytes)).find_map(Result::err).map(|error| error.kind());
    let is_soon = start.elapsed() < Duration::from_secs(1);
    report.check_eq((error, is_soon), (Some(WouldBlock), true), "a socket that does not wait says that nobody reads");
    check_resets(&mut report, address, &server);
    check_small_rooms(&mut report);
    let nowhere = SocketAddr::from((Ipv4Addr::UNSPECIFIED, address.port()));
    let reached = TcpStream::connect(nowhere).and_then(|stream| stream.peer_addr());
    report.check_eq(reached.ok(), Some(address), "0.0.0.0 is this computer");
    check_many(&mut report);
    report.finish()
}

unsafe extern "C" {
    fn ioctl(file: i32, request: u64, argument: *mut u8) -> i32;
}

type Interface = [u8; 40];

fn ask(socket: &UdpSocket, request: u64, name: &[u8]) -> Result<[u8; 24], i32> {
    let mut words: Interface = [0; 40];
    words[..name.len()].copy_from_slice(name);
    // SAFETY: each of these requests reads and writes one such structure.
    result(unsafe { ioctl(socket.as_raw_fd(), request, words.as_mut_ptr()) })?;
    Ok(words[16..].try_into().expect("24 bytes"))
}

pub fn lxif(_: &[String]) -> i32 {
    const LIST: u64 = 0x8912;
    let [flags, address, mask, index]: [u64; 4] = [0x8913, 0x8915, 0x891B, 0x8933];
    const IS_LOOPBACK: u8 = 8;
    let mut report = Report::new("LXIF");
    let socket = UdpSocket::bind("0.0.0.0:0").expect("a socket");
    let mut all: [Interface; 16] = [[0; 40]; 16];
    let mut list = [size_of_val(&all) as u64, all.as_mut_ptr().addr() as u64];
    // SAFETY: the kernel writes as many interfaces as fit.
    let answer = result(unsafe { ioctl(socket.as_raw_fd(), LIST, list.as_mut_ptr().cast()) });
    let count = list[0] as u32 as usize / size_of::<Interface>();
    report.check(answer.is_ok() && count >= 1, format_args!("{count} interfaces are listed"));
    let inside = all.iter().take(count).find(|one| one.starts_with(b"lo\0")).map(|one| &one[20..24]);
    report.check_eq(inside, Some(&[127, 0, 0, 1][..]), "one of them is lo, with its address");
    let content = |request| ask(&socket, request, b"lo");
    report.check(content(flags).is_ok_and(|words| words[0] & IS_LOOPBACK != 0), "it leads back to this machine");
    report.check(content(address).is_ok_and(|words| words[4..8] == [127, 0, 0, 1]), "it says its address alone");
    report.check(content(mask).is_ok_and(|words| words[4..8] == [255, 0, 0, 0]), "...and its mask");
    report.check(content(index).is_ok_and(|words| words[0] == 1), "...and its number");
    report.check_eq(ask(&socket, flags, b"none7").err(), Some(ENODEV), "an unknown one is ENODEV");
    report.finish()
}

unsafe extern "C" {
    fn socket(family: c_int, kind: c_int, protocol: c_int) -> c_int;
    fn if_indextoname(number: u32, name: *mut c_char) -> *mut c_char;
}

fn word(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map_or(0, |word| u32::from_ne_bytes(word.try_into().expect("4 bytes")))
}

fn ask_routes(file: &mut File, kind: u16, flags: u16, body: &[u8]) -> Vec<(u16, Vec<u8>)> {
    const HEADER: usize = 16;
    const LAST: [u16; 2] = [2, 3];
    const NUMBER: u32 = 77;
    let mut question = Vec::from((HEADER as u32 + body.len() as u32).to_ne_bytes());
    question.extend([kind, 1 | flags].iter().flat_map(|half| half.to_ne_bytes()));
    question.extend([NUMBER, 0].iter().flat_map(|word| word.to_ne_bytes()));
    question.extend(body);
    file.write_all(&question).expect("a question");
    let mut found = Vec::new();
    loop {
        let mut answer = vec![0; 32 << 10];
        let len = file.read(&mut answer).expect("an answer");
        let mut rest = &answer[..len];
        while rest.len() >= HEADER {
            let len = word(rest, 0) as usize;
            let kind = word(rest, 4) as u16;
            assert!(len >= HEADER && len <= rest.len() && word(rest, 8) == NUMBER, "a message of {len} bytes");
            found.push((kind, rest[HEADER..len].to_vec()));
            if LAST.contains(&kind) || flags == 0 {
                return found;
            }
            rest = &rest[len.next_multiple_of(4).min(rest.len())..];
        }
    }
}

pub fn lxnetlink(_: &[String]) -> i32 {
    let [netlink, raw]: [c_int; 2] = [16, 3];
    const ERROR: u16 = 2;
    const DONE: u16 = 3;
    const NEW_LINK: u16 = 16;
    const GET_LINK: u16 = 18;
    const NEW_ADDRESS: u16 = 20;
    const GET_ADDRESS: u16 = 22;
    const ALL: u16 = 0x300;
    const UNKNOWN: u16 = 1000;
    let mut report = Report::new("LXNETLINK");
    // SAFETY: only numbers.
    let number = result(unsafe { socket(netlink, raw, 0) }).expect("a netlink socket");
    // SAFETY: the descriptor is new and only used here.
    let mut file = unsafe { File::from_raw_fd(number) };
    let links = ask_routes(&mut file, GET_LINK, ALL, &[0; 16]);
    let is_loop = |(kind, body): &(u16, Vec<u8>)| *kind == NEW_LINK && word(body, 4) == 1;
    report.check(links.iter().any(is_loop), format_args!("{} messages list the links, lo as number 1", links.len()));
    report.check_eq(links.last().map(|(kind, _)| *kind), Some(DONE), "...and the last one says that it is the last");
    let has_text = |text: &[u8]| links.iter().any(|(_, body)| body.windows(text.len()).any(|part| part == text));
    report.check(has_text(b"lo\0"), "...with its name");
    let addresses = ask_routes(&mut file, GET_ADDRESS, ALL, &[2, 0, 0, 0, 0, 0, 0, 0]);
    let own = |(kind, body): &(u16, Vec<u8>)| {
        *kind == NEW_ADDRESS && body[..2] == [2, 8] && body.windows(4).any(|part| part == [127, 0, 0, 1])
    };
    report.check(addresses.iter().any(own), "the addresses have 127.0.0.1/8");
    let one = ask_routes(&mut file, GET_LINK, 0, &[0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    report.check(one.len() == 1 && is_loop(&one[0]), "one link can be asked for by its number");
    let missing = ask_routes(&mut file, GET_LINK, 0, &[0, 0, 0, 0, 99, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let error = missing.first().map(|(kind, body)| (*kind, word(body, 0).cast_signed()));
    report.check_eq(error, Some((ERROR, -ENODEV)), "one that is not there is ENODEV");
    const GET_ROUTE: u16 = 26;
    const TO_THIS_COMPUTER: u8 = 2;
    let question = [2, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 1, 0, 127, 0, 0, 1];
    let route = ask_routes(&mut file, GET_ROUTE, 0, &question);
    let from = [8, 0, 7, 0, 127, 0, 0, 1];
    let has_more = |body: &[u8]| body.windows(8).position(|part| part == from).is_some_and(|at| at + 8 < body.len());
    let is_right = route.first().is_some_and(|(_, body)| body[7] == TO_THIS_COMPUTER && has_more(body));
    report.check(is_right, "a route to this computer has its source, and more behind it, as nmap counts on");
    let error = ask_routes(&mut file, UNKNOWN, 0, &[]).first().map(|(kind, _)| *kind);
    report.check_eq(error, Some(ERROR), "a question that nobody knows is an error, and no silence");
    let mut name = [0u8; 16];
    // SAFETY: the library writes at most 16 bytes.
    let is_named = !unsafe { if_indextoname(1, name.as_mut_ptr().cast()) }.is_null();
    report.check(is_named && name.starts_with(b"lo\0"), "link number 1 is lo for the C library, too");
    report.finish()
}

fn question(name: &str) -> Vec<u8> {
    let mut bytes = vec![0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.') {
        bytes.push(label.len() as u8);
        bytes.extend(label.bytes());
    }
    bytes.extend([0, 0, 1, 0, 1]);
    bytes
}

fn name_server() -> SocketAddr {
    let text = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    let address = text.lines().find_map(|line| line.strip_prefix("nameserver")?.trim().parse::<Ipv4Addr>().ok());
    SocketAddr::from((address.unwrap_or(Ipv4Addr::new(10, 0, 2, 3)), 53))
}

/// The address is the last thing in an answer with a single record, and its first record is as good as any.
fn address_in(answer: &[u8]) -> Option<Ipv4Addr> {
    let at = answer.windows(6).position(|bytes| bytes == [0, 1, 0, 1, 0xC0, 0x0C]).map_or(0, |at| at + 4);
    let record = answer.get(at..)?;
    let is_address = record.get(2..6)? == [0, 1, 0, 1];
    let bytes: [u8; 4] = record.get(12..16)?.try_into().ok()?;
    is_address.then(|| bytes.into())
}

pub fn lxinet(_: &[String]) -> i32 {
    let mut report = Report::new("LXINET");
    let socket = UdpSocket::bind("0.0.0.0:0").expect("a socket");
    socket.send_to(&question(NAME), name_server()).expect("sendto");
    report.check_eq(state_of(socket.as_raw_fd(), POLL_IN, WAIT_MS), POLL_IN, "poll sees the answer of the name server");
    let mut answer = [0; 512];
    let len = socket.recv(&mut answer).unwrap_or(0);
    let Some(address) = address_in(&answer[..len]) else {
        report.fail(format_args!("no address for {NAME} in {len} bytes"));
        return report.finish();
    };
    let mut stream = TcpStream::connect((address, 80)).expect("connect");
    report.check_eq(state_of(stream.as_raw_fd(), POLL_OUT, WAIT_MS), POLL_OUT, "poll sees the connection");
    write!(stream, "GET / HTTP/1.1\r\nHost: {NAME}\r\nConnection: close\r\n\r\n").expect("a request");
    report.check(state_of(stream.as_raw_fd(), POLL_IN, WAIT_MS) & POLL_IN != 0, "poll sees the response");
    let mut text = Vec::new();
    stream.read_to_end(&mut text).expect("a response");
    report.check(text.starts_with(b"HTTP/1.1 200"), format_args!("{NAME} answers with a page of {} bytes", text.len()));
    report.finish()
}

unsafe extern "C" {
    fn res_query(name: *const c_char, class: c_int, kind: c_int, answer: *mut u8, room: c_int) -> c_int;
}

pub fn lxgai(_: &[String]) -> i32 {
    let mut report = Report::new("LXGAI");
    let found: Vec<SocketAddr> = (NAME, 80).to_socket_addrs().map(Iterator::collect).unwrap_or_default();
    report.check(found.iter().any(SocketAddr::is_ipv4), format_args!("getaddrinfo finds {NAME}"));
    let name = CString::new(NAME).expect("a name without a zero");
    let mut answer = [0; 1024];
    // SAFETY: the name ends with a zero, and the library writes at most 1024 bytes.
    let len = unsafe { res_query(name.as_ptr(), 1, 1, answer.as_mut_ptr(), 1024) };
    report.check(len > 12, format_args!("res_query has an answer of {len} bytes"));
    report.finish()
}

/// Looks up names again and again: `lxdns [THREADS [TIMES [PAUSE_MS]]]`.
pub fn lxdns(arguments: &[String]) -> i32 {
    const NAMES: [&str; 4] = [NAME, "cloudflare.com", "github.com", "wikipedia.org"];
    const SLOW: Duration = Duration::from_secs(2);
    let number = |at: usize, usual: usize| arguments.get(at).and_then(|text| text.parse().ok()).unwrap_or(usual);
    let (threads, times, pause) = (number(0, 1), number(1, 200), number(2, 50));
    let mut report = Report::new("LXDNS");
    let took = Mutex::new(Vec::new());
    let failed = Mutex::new(0);
    scope(|scope| {
        for thread in 0..threads {
            let (took, failed) = (&took, &failed);
            scope.spawn(move || {
                for at in 0..times {
                    let start = Instant::now();
                    let is_found = (NAMES[(at + thread) % NAMES.len()], 443).to_socket_addrs().is_ok();
                    took.lock().expect("the lock").push(start.elapsed());
                    *failed.lock().expect("the lock") += usize::from(!is_found);
                    sleep(Duration::from_millis(pause as u64));
                }
            });
        }
    });
    let took = took.into_inner().expect("the lock");
    let slow = took.iter().filter(|&&time| time >= SLOW).count();
    let mean = took.iter().sum::<Duration>() / took.len().max(1) as u32;
    report.say(format_args!("{} lookups, {mean:?} each, the longest {:?}", took.len(), took.iter().max()));
    report.check_eq((failed.into_inner().ok(), slow), (Some(0), 0), "every name is found, and none after two seconds");
    report.finish()
}
