use std::ffi::{c_int, c_void};
use std::fs::File;
use std::io::{IoSlice, IoSliceMut, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
use std::ptr::null_mut;
use std::time::Instant;

use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::memory::PAGE;
use crate::report::Report;
use crate::signals::{IGNORE, PIPE, set_action};
use crate::waits::*;

pub const EINPROGRESS: i32 = 115;
pub const EISCONN: i32 = 106;
pub const ECONNREFUSED: i32 = 111;
const EMSGSIZE: i32 = 90;
const ENOTSOCK: i32 = 88;
const ENOPROTOOPT: i32 = 92;

const INTERNET: c_int = 2;
const UNIX: c_int = 1;
pub const STREAM: c_int = 1;
pub const DATAGRAM: c_int = 2;

#[repr(C)]
struct Address {
    family: u16,
    port: [u8; 2],
    number: [u8; 4],
    rest: [u8; 8],
}

impl From<SocketAddr> for Address {
    fn from(address: SocketAddr) -> Self {
        let SocketAddr::V4(address) = address else { panic!("{address} is not of the old kind") };
        Self {
            family: INTERNET as u16,
            port: address.port().to_be_bytes(),
            number: address.ip().octets(),
            rest: [0; 8],
        }
    }
}

#[repr(C)]
struct Message {
    name: *mut c_void,
    name_len: u32,
    parts: *mut Part,
    count: usize,
    control: *mut c_void,
    control_len: usize,
    flags: c_int,
}

const MOST_FILES: usize = 16;

#[repr(C)]
struct Files {
    len: usize,
    level: c_int,
    kind: c_int,
    numbers: [RawFd; MOST_FILES],
}

#[repr(C)]
struct OneFile {
    len: usize,
    level: c_int,
    kind: c_int,
    number: RawFd,
    _rest: c_int,
}

const HEADER: usize = 16;

unsafe extern "C" {
    fn socket(family: c_int, kind: c_int, protocol: c_int) -> c_int;
    #[link_name = "connect"]
    fn ask_connect(socket: c_int, address: *const Address, len: u32) -> c_int;
    #[link_name = "bind"]
    fn ask_bind(socket: c_int, address: *const u8, len: u32) -> c_int;
    fn getsockopt(socket: c_int, level: c_int, option: c_int, value: *mut c_void, len: *mut u32) -> c_int;
    fn setsockopt(socket: c_int, level: c_int, option: c_int, value: *const c_void, len: u32) -> c_int;
    fn sendmsg(socket: c_int, message: *const Message, flags: c_int) -> isize;
    fn recvmsg(socket: c_int, message: *mut Message, flags: c_int) -> isize;
}

pub fn new_socket(kind: c_int) -> OwnedFd {
    new_socket_of(INTERNET, kind)
}

pub fn new_socket_of(family: c_int, kind: c_int) -> OwnedFd {
    // SAFETY: nobody else owns the new descriptor.
    unsafe { OwnedFd::from_raw_fd(result(socket(family, kind, 0)).expect("socket")) }
}

pub fn tcp_without_waiting() -> OwnedFd {
    new_socket(STREAM | O_NONBLOCK)
}

pub fn connect(socket: &impl AsRawFd, to: SocketAddr) -> Result<i32, i32> {
    // SAFETY: the kernel only reads the address.
    result(unsafe { ask_connect(socket.as_raw_fd(), &to.into(), size_of::<Address>() as u32) })
}

pub fn connect_to_nobody(socket: &impl AsRawFd) -> Result<i32, i32> {
    let nobody = Address { family: 0, port: [0; 2], number: [0; 4], rest: [0; 8] };
    // SAFETY: the kernel only reads the address.
    result(unsafe { ask_connect(socket.as_raw_fd(), &nobody, size_of::<Address>() as u32) })
}

pub fn bind(socket: &impl AsRawFd, at: SocketAddr) -> Result<i32, i32> {
    let address = Address::from(at);
    // SAFETY: the kernel only reads the address.
    result(unsafe { ask_bind(socket.as_raw_fd(), (&raw const address).cast(), size_of::<Address>() as u32) })
}

pub fn bind_to_bytes(socket: &impl AsRawFd, address: &[u8]) -> Result<i32, i32> {
    // SAFETY: the kernel only reads the address.
    result(unsafe { ask_bind(socket.as_raw_fd(), address.as_ptr(), address.len() as u32) })
}

pub fn bind_to_any_name(socket: &impl AsRawFd) -> Result<i32, i32> {
    bind_to_bytes(socket, &(UNIX as u16).to_ne_bytes())
}

pub const GENERAL: c_int = 1;
pub const REUSE_ADDRESS: c_int = 2;
const ERROR: c_int = 4;

pub fn option(socket: &impl AsRawFd, level: c_int, option: c_int) -> Result<i32, i32> {
    let (mut value, mut len) = (-12345, 4);
    // SAFETY: the kernel writes at most four bytes.
    let answer = result(unsafe { getsockopt(socket.as_raw_fd(), level, option, (&raw mut value).cast(), &mut len) });
    assert!(answer.is_ok() || value == -12345, "a refused option leaves the value alone");
    answer.map(|_| value)
}

pub fn set_option(socket: &impl AsRawFd, level: c_int, option: c_int, value: i32) -> Result<i32, i32> {
    // SAFETY: the kernel reads four bytes.
    result(unsafe { setsockopt(socket.as_raw_fd(), level, option, (&raw const value).cast(), 4) })
}

pub fn set_bytes(socket: &impl AsRawFd, level: c_int, option: c_int, value: &[u8]) -> Result<i32, i32> {
    // SAFETY: the kernel reads as many bytes as there are.
    result(unsafe { setsockopt(socket.as_raw_fd(), level, option, value.as_ptr().cast(), value.len() as u32) })
}

pub fn bytes_of(socket: &impl AsRawFd, level: c_int, option: c_int, room: usize) -> Result<Vec<u8>, i32> {
    let (mut bytes, mut len) = (vec![0; room], room as u32);
    // SAFETY: the kernel writes at most as many bytes as there is room for.
    result(unsafe { getsockopt(socket.as_raw_fd(), level, option, bytes.as_mut_ptr().cast(), &mut len) })?;
    bytes.truncate(len as usize);
    Ok(bytes)
}

pub fn set_linger(socket: &impl AsRawFd, on_and_seconds: [i32; 2]) -> Result<i32, i32> {
    const LINGER: c_int = 13;
    // SAFETY: the kernel reads eight bytes.
    result(unsafe { setsockopt(socket.as_raw_fd(), GENERAL, LINGER, on_and_seconds.as_ptr().cast(), 8) })
}

pub fn error_of(socket: &OwnedFd) -> i32 {
    option(socket, GENERAL, ERROR).expect("SO_ERROR")
}

pub fn lxsockopt(_: &[String]) -> i32 {
    let [kind, send_room, receive_room, peer, listens, family]: [c_int; 6] = [3, 7, 8, 17, 30, 39];
    const TCP: c_int = 6;
    const NO_DELAY: c_int = 1;
    const PATH: &str = "/tmp/lxsockopt.sock";
    let mut report = Report::new("LXSOCKOPT");
    let (mut one, mut other) = UnixStream::pair().expect("a pair of sockets");
    let get = |number| option(&one, GENERAL, number);
    let room = get(send_room).expect("SO_SNDBUF");
    report.check(room >= 4096 && get(receive_room).is_ok_and(|room| room > 0), "there is room to send and to receive");
    let found = [get(kind), get(family), get(ERROR), get(listens)];
    report.check_eq(found, [Ok(STREAM), Ok(UNIX), Ok(0), Ok(0)], "kind, family, error and whether it listens");
    let changed = [1, 0].map(|value| {
        set_option(&one, GENERAL, REUSE_ADDRESS, value).expect("SO_REUSEADDR");
        get(REUSE_ADDRESS).map(|value| value != 0)
    });
    report.check_eq(changed, [Ok(true), Ok(false)], "SO_REUSEADDR is set and cleared");
    set_option(&one, GENERAL, send_room, 2048).expect("SO_SNDBUF");
    report.check(get(send_room).is_ok_and(|room| room >= 2048), "SO_SNDBUF gives back at least what was asked for");
    let (mut owner, mut len) = ([0_i32; 3], 12);
    // SAFETY: the kernel writes at most twelve bytes.
    unsafe { getsockopt(one.as_raw_fd(), GENERAL, peer, owner.as_mut_ptr().cast(), &mut len) };
    report.check_eq((len, owner[0]), (12, std::process::id() as i32), "SO_PEERCRED names this process");
    report.check_eq(get(9999), Err(ENOPROTOOPT), "an unknown option is refused");
    let (reader, _writer) = std::io::pipe().expect("a pipe");
    report.check_eq(option(&reader, GENERAL, kind), Err(ENOTSOCK), "a pipe is no socket");
    other.set_nonblocking(true).expect("F_SETFL");
    let bytes = vec![0x5A; room as usize / 4];
    let written = other.write(&bytes).ok();
    let is_same = one.read_exact(&mut vec![0; bytes.len()]).is_ok();
    report.check_eq((written, is_same), (Some(bytes.len()), true), "a quarter of the room is taken in one go");
    let datagrams = UdpSocket::bind("127.0.0.1:0").expect("a socket");
    let found = [kind, family].map(|number| option(&datagrams, GENERAL, number));
    report.check_eq(found, [Ok(DATAGRAM), Ok(INTERNET)], "kind and family of a UDP socket");
    _ = std::fs::remove_file(PATH);
    let server = UnixListener::bind(PATH).expect(PATH);
    report.check_eq(option(&server, GENERAL, listens), Ok(1), "a listening socket says so");
    std::fs::remove_file(PATH).expect(PATH);
    let stream = tcp_without_waiting();
    set_option(&stream, TCP, NO_DELAY, 1).expect("TCP_NODELAY");
    report.check(option(&stream, TCP, NO_DELAY).is_ok_and(|value| value != 0), "TCP_NODELAY reads back");
    report.finish()
}

fn message(parts: &mut [Part], files: Option<&mut Files>) -> Message {
    let (control, control_len) = files.map_or((null_mut(), 0), |files| ((&raw mut *files).cast(), files.len));
    Message {
        name: null_mut(),
        name_len: 0,
        parts: parts.as_mut_ptr(),
        count: parts.len(),
        control,
        control_len,
        flags: 0,
    }
}

fn send_parts(socket: RawFd, parts: &mut [Part], files: Option<&mut Files>, flags: c_int) -> Result<usize, i32> {
    // SAFETY: the kernel only reads, and refuses parts that are not there.
    let len = unsafe { sendmsg(socket, &message(parts, files), flags) };
    usize::try_from(len).map_err(|_| last_error())
}

pub fn send(socket: &impl AsRawFd, bytes: &[u8], file: Option<BorrowedFd>) -> Result<usize, i32> {
    send_with(socket, bytes, file, 0)
}

fn send_with(socket: &impl AsRawFd, bytes: &[u8], file: Option<BorrowedFd>, flags: c_int) -> Result<usize, i32> {
    const RIGHTS: c_int = 1;
    let mut files = Files { len: HEADER + 4, level: GENERAL, kind: RIGHTS, numbers: [0; MOST_FILES] };
    let files = file.map(|file| {
        files.numbers[0] = file.as_raw_fd();
        &mut files
    });
    send_parts(
        socket.as_raw_fd(),
        &mut [Part { start: bytes.as_ptr().cast_mut().cast(), len: bytes.len() }],
        files,
        flags,
    )
}

pub fn send_two_files(socket: &impl AsRawFd, files: [BorrowedFd; 2]) -> Result<usize, i32> {
    const RIGHTS: c_int = 1;
    let mut control =
        files.map(|file| OneFile { len: HEADER + 4, level: GENERAL, kind: RIGHTS, number: file.as_raw_fd(), _rest: 0 });
    let mut parts = [Part { start: c"two".as_ptr().cast_mut().cast(), len: 3 }];
    let message = Message {
        control: control.as_mut_ptr().cast(),
        control_len: size_of_val(&control),
        ..message(&mut parts, None)
    };
    // SAFETY: the kernel only reads.
    usize::try_from(unsafe { sendmsg(socket.as_raw_fd(), &message, 0) }).map_err(|_| last_error())
}

pub struct Found {
    pub len: usize,
    pub flags: c_int,
    pub files: Vec<OwnedFd>,
}

pub fn receive_in_parts(socket: &impl AsRawFd, rooms: [&mut [u8]; 2], flags: c_int) -> Result<Found, i32> {
    let mut files = Files { len: size_of::<Files>(), level: 0, kind: 0, numbers: [0; MOST_FILES] };
    let mut parts = rooms.map(|room| Part { start: room.as_mut_ptr().cast(), len: room.len() });
    let mut message = message(&mut parts, Some(&mut files));
    // SAFETY: the kernel writes at most as much as fits.
    let len = usize::try_from(unsafe { recvmsg(socket.as_raw_fd(), &mut message, flags) }).map_err(|_| last_error())?;
    let count = if message.control_len > 0 { (files.len - HEADER) / 4 } else { 0 };
    // SAFETY: nobody else owns the new descriptors.
    let files = files.numbers[..count].iter().map(|&number| unsafe { OwnedFd::from_raw_fd(number) }).collect();
    Ok(Found { len, flags: message.flags, files })
}

pub type SideData = ((c_int, c_int), Vec<u8>);

pub fn receive_side_data(socket: &impl AsRawFd) -> Result<Vec<SideData>, i32> {
    let (mut byte, mut control) = ([0], [0_u64; 64]);
    let mut parts = [Part { start: byte.as_mut_ptr().cast(), len: 1 }];
    let mut message = message(&mut parts, None);
    (message.control, message.control_len) = (control.as_mut_ptr().cast(), size_of_val(&control));
    // SAFETY: the kernel writes into the byte and the words.
    result(unsafe { recvmsg(socket.as_raw_fd(), &mut message, 0) } as i32)?;
    let (mut found, mut at) = (Vec::new(), 0);
    while at < message.control_len / 8 {
        let [len, kinds] = [control[at] as usize, control[at + 1] as usize];
        let bytes = control[at + 2..].iter().flat_map(|word| word.to_ne_bytes()).take(len - HEADER).collect();
        found.push(((kinds as u32 as c_int, (kinds >> 32) as c_int), bytes));
        at += len.div_ceil(8);
    }
    Ok(found)
}

pub fn send_with_number(socket: &impl AsRawFd, level: c_int, kind: c_int, number: i32) -> Result<usize, i32> {
    let mut control = OneFile { len: HEADER + 4, level, kind, number, _rest: 0 };
    let mut parts = [Part { start: c"x".as_ptr().cast_mut().cast(), len: 1 }];
    let message =
        Message { control: (&raw mut control).cast(), control_len: size_of_val(&control), ..message(&mut parts, None) };
    // SAFETY: the kernel only reads.
    usize::try_from(unsafe { sendmsg(socket.as_raw_fd(), &message, 0) }).map_err(|_| last_error())
}

pub fn receive(socket: &UnixStream, room: &mut [u8], flags: c_int) -> Result<(usize, Vec<OwnedFd>), i32> {
    receive_in_parts(socket, [room, &mut []], flags).map(|found| (found.len, found.files))
}

fn check_vectors(report: &mut Report) {
    let server = TcpListener::bind("127.0.0.1:0").expect("a server");
    let mut client = TcpStream::connect(server.local_addr().expect("an address")).expect("connect");
    client.set_nodelay(true).expect("TCP_NODELAY");
    let (mut there, _) = server.accept().expect("accept");
    let texts = [&b"both parts"[..], b" come at once"].map(IoSlice::new);
    let mut room = [0; 64];
    let whole = (0..50).all(|_| {
        let sent = client.write_vectored(&texts).expect("writev");
        [sent, there.read(&mut room).expect("read")] == [23; 2]
    });
    report.check(whole, "what writev sends arrives as one");
    let (from, to) = UnixDatagram::pair().expect("a pair of sockets");
    let mut from = File::from(OwnedFd::from(from));
    let lens = [from.write_vectored(&texts).ok(), to.recv(&mut room).ok()];
    report.check_eq(lens, [Some(23); 2], "...and as one message");
    from.write_all(b"both parts").expect("write");
    let (mut start, mut rest) = ([0; 5], [0; 20]);
    let len = File::from(OwnedFd::from(to)).read_vectored(&mut [&mut start[..], &mut rest].map(IoSliceMut::new));
    report.check_eq(
        (len.ok(), &start, &rest[..5]),
        (Some(10), b"both ", &b"parts"[..]),
        "readv takes one message apart",
    );
}

pub fn lxmsg(_: &[String]) -> i32 {
    const CLOSE_NEW_ON_EXEC: c_int = 0x4000_0000;
    const DO_NOT_WAIT: c_int = 0x40;
    let mut report = Report::new("LXMSG");
    let (one, other) = UnixStream::pair().expect("a pair of sockets");
    let mut texts = [b"AAA".to_vec(), b"BBBB".to_vec(), b"CC".to_vec()];
    let mut parts = texts.each_mut().map(|text| Part { start: text.as_mut_ptr().cast(), len: text.len() });
    let sent = send_parts(one.as_raw_fd(), &mut parts, None, 0);
    let mut room = [0; 16];
    let taken = receive(&other, &mut room, 0).map(|(len, files)| (len, files.len()));
    report.check(
        sent == Ok(9) && taken == Ok((9, 0)) && room.starts_with(b"AAABBBBCC"),
        "three parts arrive as one text",
    );
    let mut letters: Vec<u8> = (0..1000).map(|at| b'a' + (at % 26) as u8).collect();
    let mut parts: Vec<Part> =
        letters.iter_mut().map(|letter| Part { start: (&raw mut *letter).cast(), len: 1 }).collect();
    let sent = send_parts(one.as_raw_fd(), &mut parts, None, 0);
    let mut whole = [0; 1000];
    let taken = receive(&other, &mut whole, 0).map(|(len, _)| len);
    report.check(sent == Ok(1000) && taken == Ok(1000) && whole == letters[..], "so do a thousand");
    let mut large = vec![7_u8; 300_000];
    let reader = other.try_clone().expect("a copy");
    let taker = std::thread::spawn(move || (&reader).read_exact(&mut vec![0; 300_000]).is_ok());
    let mut parts = large.chunks_mut(100_000).map(|part| Part { start: part.as_mut_ptr().cast(), len: part.len() });
    let mut parts: [Part; 3] = std::array::from_fn(|_| parts.next().expect("a part"));
    let sent = send_parts(one.as_raw_fd(), &mut parts, None, 0);
    report.check(sent == Ok(300_000) && taker.join().is_ok_and(|all| all), "...and all of a very long text");
    let nowhere = || Part { start: 0x10 as *mut c_void, len: 8 };
    report.check_eq(
        send_parts(one.as_raw_fd(), &mut [nowhere()], None, 0),
        Err(EFAULT),
        "a part outside the memory is EFAULT",
    );
    let bad = Message { parts: 0x10 as *mut Part, count: 2, ..message(&mut [], None) };
    // SAFETY: the kernel refuses the list.
    let answer = result(unsafe { sendmsg(one.as_raw_fd(), &bad, 0) } as i32);
    report.check_eq(answer, Err(EFAULT), "...and so is a list of parts outside of it");
    one.set_nonblocking(true).expect("F_SETFL");
    let refused = std::iter::repeat_with(|| send(&one, &[0; 4096], None)).take(4096).find_map(Result::err);
    report.check_eq(refused, Some(EAGAIN), "a full socket refuses more");
    one.set_nonblocking(false).expect("F_SETFL");
    let refused = [None, Some(one.as_fd())].map(|file| send_with(&one, &[0; 4096], file, DO_NOT_WAIT));
    report.check_eq(refused, [Err(EAGAIN); 2], "MSG_DONTWAIT does not wait for room");
    let (alone, gone) = UnixStream::pair().expect("a pair of sockets");
    drop(gone);
    set_action(PIPE, IGNORE, 0, 0).expect("sigaction");
    report.check_eq(send(&alone, b"z", None), Err(EPIPE), "sending to a closed end is EPIPE");
    let (one, other) = UnixStream::pair().expect("a pair of sockets");
    let payload = memory_file("lxmsg-pass", 0).expect("memfd_create");
    send(&one, b"f", Some(payload.as_fd())).expect("sendmsg");
    let (_, files) = receive(&other, &mut room, CLOSE_NEW_ON_EXEC).expect("recvmsg");
    let flags: Vec<_> = files.iter().map(|file| control(file.as_raw_fd(), F_GETFD, 0)).collect();
    report.check_eq(flags, [Ok(1)], "a descriptor arrives, and MSG_CMSG_CLOEXEC sets FD_CLOEXEC");
    check_vectors(&mut report);
    let datagrams = UdpSocket::bind("127.0.0.1:0").expect("a socket");
    let error = datagrams.send_to(&vec![0; 1 << 20], "127.0.0.1:9").map_err(|error| error.raw_os_error());
    report.check_eq(error, Err(Some(EMSGSIZE)), "a datagram that is too long is refused");
    report.finish()
}

fn check_senders(report: &mut Report) {
    const SOCKET: i32 = 1;
    const WANTS_SENDER: i32 = 16;
    const SENDER: [u64; 2] = [28, 2 << 32 | 1];
    const USER: i64 = 102;
    const GROUP: i64 = 104;
    let [user, group] = [USER, GROUP].map(|call| raw_call(call, [0; 4]).expect("a number") as u32);
    let own = [std::process::id(), user, group];
    let ask = |socket: &OwnedFd| {
        let (mut byte, mut side) = ([0], [0_u64; 8]);
        let mut parts = [Part { start: byte.as_mut_ptr().cast(), len: 1 }];
        let mut message = message(&mut parts, None);
        (message.control, message.control_len) = (side.as_mut_ptr().cast(), 64);
        // SAFETY: the kernel writes into the byte and the words.
        let len = result(unsafe { recvmsg(socket.as_raw_fd(), &mut message, 0) } as i32);
        let ids = [side[2] as u32, (side[2] >> 32) as u32, side[3] as u32];
        (len, message.control_len, [side[0], side[1]], ids)
    };
    let streams = UnixStream::pair().expect("a pair of sockets");
    let datagrams = UnixDatagram::pair().expect("a pair of sockets");
    for (what, [from, to]) in
        [("a stream", [streams.0.into(), streams.1.into()]), ("datagrams", [datagrams.0.into(), datagrams.1.into()])]
            as [(&str, [OwnedFd; 2]); 2]
    {
        let one = 1_i32;
        // SAFETY: the option is one number.
        result(unsafe { setsockopt(to.as_raw_fd(), SOCKET, WANTS_SENDER, (&raw const one).cast(), 4) })
            .expect("option");
        send(&from, b"x", None).expect("sendmsg");
        report.check_eq(ask(&to), (Ok(1), 32, SENDER, own), format_args!("who asks hears who sends {what}"));
    }
}

pub fn lxscm(_: &[String]) -> i32 {
    const LEN: usize = 64 << 10;
    let mut report = Report::new("LXSCM");
    let (here, mut there) = UnixStream::pair().expect("a pair of sockets");
    let file = File::from(memory_file("lxscm", 0).expect("memfd_create"));
    file.set_len(LEN as u64).expect("ftruncate");
    let mine = Map::shared(file.as_fd(), LEN).expect("a shared mapping");
    mine.fill(0xA7);
    let (mut kept, passed) = UnixStream::pair().expect("a pair of sockets");
    let child = in_child(|| {
        let mut byte = [0];
        let Ok((1, files)) = receive(&there, &mut byte, 0) else { return 1 };
        let Ok(map) = Map::shared(files[0].as_fd(), LEN) else { return 2 };
        if !map.holds(0xA7) {
            return 3;
        }
        [0, 2 * PAGE, LEN - 1].into_iter().for_each(|at| map.set(at, 0x11_u8));
        let Ok((1, files)) = receive(&there, &mut byte, 0) else { return 4 };
        let mut socket = UnixStream::from(files.into_iter().next().expect("one descriptor"));
        let mut reply = [0; 5];
        let is_heard = socket.write_all(b"from the child").and_then(|()| socket.read_exact(&mut reply));
        i32::from(is_heard.is_err() || &reply != b"REPLY" || there.write_all(b"d").is_err()) * 5
    });
    send(&here, b"F", Some(file.as_fd())).expect("sendmsg");
    send(&here, b"S", Some(passed.as_fd())).expect("sendmsg");
    let mut text = [0; 14];
    let is_heard = kept.read_exact(&mut text).and_then(|()| kept.write_all(b"REPLY")).is_ok();
    report.check(is_heard && &text == b"from the child", "a child writes through a socket passed to it");
    report.check_eq(child.wait(), Exit(0), "...reads the answer, and sees the memory of a passed memfd");
    let changed = [0, 2 * PAGE, LEN - 1].map(|at| mine.get::<u8>(at));
    report.check_eq((changed, mine.get::<u8>(1)), ([0x11; 3], 0xA7), "its writes to that memory arrive here");
    check_senders(&mut report);
    report.finish()
}

type Set = [u64; 16];

unsafe extern "C" {
    fn select(count: i32, reads: *mut Set, writes: *mut Set, others: *mut Set, time: *mut [i64; 2]) -> i32;
}

fn set_of(numbers: &[i32]) -> Set {
    let mut set = [0; 16];
    numbers.iter().for_each(|&number| set[number as usize / 64] |= 1 << (number % 64));
    set
}

pub fn lxselect(_: &[String]) -> i32 {
    const MS: i64 = 1000;
    let mut report = Report::new("LXSELECT");
    let ask = |reads: &mut Set, writes: &mut Set, ms: i64| {
        let mut time = [ms / 1000, ms % 1000 * MS];
        // SAFETY: the sets are as large as `count` says, and there is no third one.
        let answer = unsafe { select(1024, reads, writes, std::ptr::null_mut(), &mut time) };
        (result(answer), time[0] * 1000 + time[1] / MS)
    };
    let (mut reader, mut writer) = std::io::pipe().expect("a pipe");
    let far = duplicate(reader.as_raw_fd(), Some(700), 0).expect("dup3");
    let (from, to) = (reader.as_raw_fd(), writer.as_raw_fd());
    let (mut reads, mut writes) = (set_of(&[from, far]), set_of(&[to]));
    report.check_eq(ask(&mut reads, &mut writes, 1000).0, Ok(1), "an empty pipe can only be written");
    report.check_eq((reads, writes), (set_of(&[]), set_of(&[to])), "...and only that stays in the sets");
    writer.write_all(b"x").expect("a byte");
    let (mut reads, mut writes) = (set_of(&[from, far]), set_of(&[to]));
    report.check_eq(ask(&mut reads, &mut writes, 1000).0, Ok(3), "each descriptor that is ready counts");
    report.check_eq(reads, set_of(&[from, far]), "...up to large numbers");
    reader.read_exact(&mut [0]).expect("the byte");
    let start = Instant::now();
    let (answer, left) = ask(&mut set_of(&[from]), &mut set_of(&[]), 60);
    let waited = start.elapsed().as_millis();
    report.check_eq((answer, left), (Ok(0), 0), "nothing is ready when the time is over");
    report.check((50..500).contains(&waited), format_args!("...after {waited} ms"));
    close(far);
    report.check_eq(ask(&mut set_of(&[far]), &mut set_of(&[]), 0).0, Err(EBADF), "a closed descriptor is EBADF");
    report.finish()
}

fn count_arrivals(file: &impl AsRawFd, mut arrive: impl FnMut()) -> usize {
    let watch = Watch::new().expect("epoll_create1");
    watch.add(file.as_raw_fd(), POLL_IN | EDGE, 1).expect("epoll_ctl");
    (0..3).map(|_| arrive()).map(|()| watch.wait(Some(2000)).len()).sum()
}

fn check_arrivals(report: &mut Report) {
    const LOCAL: &str = "127.0.0.1:0";
    const NAME: &str = "/tmp/lxepoll-server";
    let datagrams = UdpSocket::bind(LOCAL).expect("a socket");
    let to = datagrams.local_addr().expect("an address");
    let sender = UdpSocket::bind(LOCAL).expect("a socket");
    let found = count_arrivals(&datagrams, || _ = sender.send_to(b"x", to).expect("a datagram"));
    report.check_eq(found, 3, "each datagram is an event, whoever has read the ones before");
    let server = TcpListener::bind(LOCAL).expect("a server");
    let to = server.local_addr().expect("an address");
    let mut clients = Vec::new();
    let found = count_arrivals(&server, || clients.push(TcpStream::connect(to).expect("a connection")));
    report.check_eq(found, 3, "...and each client that comes");
    let (there, _) = server.accept().expect("a client");
    let found = count_arrivals(&there, || (&clients[0]).write_all(b"x").expect("a byte"));
    report.check_eq(found, 3, "...and what each client sends");
    _ = std::fs::remove_file(NAME);
    let server = UnixListener::bind(NAME).expect(NAME);
    let mut clients = Vec::new();
    let found = count_arrivals(&server, || clients.push(UnixStream::connect(NAME).expect("a connection")));
    report.check_eq(found, 3, "...and those of a local server");
    std::fs::remove_file(NAME).expect(NAME);
}

fn check_ends(report: &mut Report) {
    const ENDED: u32 = 0x2000;
    const HUNG_UP: u32 = 0x10;
    let streams = UnixStream::pair().expect("a pair of sockets");
    let datagrams = UnixDatagram::pair().expect("a pair of sockets");
    let watch = Watch::new().expect("epoll_create1");
    let look = |file: RawFd| {
        watch.add(file, POLL_IN | ENDED, 0).expect("epoll_ctl");
        let events = watch.wait(Some(0)).first().map_or(0, |event| event.0);
        watch.remove(file).expect("epoll_ctl");
        events
    };
    let files = [streams.0.as_raw_fd(), datagrams.0.as_raw_fd()];
    let before = files.map(look);
    streams.0.shutdown(Shutdown::Read).expect("shutdown");
    datagrams.0.shutdown(Shutdown::Read).expect("shutdown");
    let deaf = files.map(look);
    streams.0.shutdown(Shutdown::Write).expect("shutdown");
    datagrams.0.shutdown(Shutdown::Write).expect("shutdown");
    let both = files.map(look);
    let wanted = [[0; 2], [POLL_IN | ENDED; 2], [POLL_IN | ENDED | HUNG_UP; 2]];
    report.check_eq([before, deaf, both], wanted, "a socket that hears no more tells its own program");
    set_action(PIPE, IGNORE, 0, 0).expect("sigaction");
    report.check_eq(send(&streams.1, b"x", None), Err(EPIPE), "...and the other side cannot write to it");
}

pub fn lxepoll(_: &[String]) -> i32 {
    let mut report = Report::new("LXEPOLL");
    let watch = Watch::new().expect("epoll_create1");
    let mut event = File::from(event_file(0).expect("eventfd"));
    let (mut reader, mut writer) = std::io::pipe().expect("a pipe");
    watch.add(event.as_raw_fd(), POLL_IN | EDGE, 7).expect("epoll_ctl");
    let one = 1_u64.to_ne_bytes();
    event.write_all(&one).expect("one more");
    report.check_eq(watch.wait(Some(2000)), [(POLL_IN, 7)], "the first event is reported");
    event.read_exact(&mut [0; 8]).and_then(|()| event.write_all(&one)).expect("a new event");
    report.check_eq(watch.wait(Some(2000)).len(), 1, "one after a read that nobody saw is reported, too");
    report.check_eq(watch.wait(Some(60)).len(), 0, "a descriptor that stays ready is not reported again");
    let cycles = (0..100).filter(|_| {
        event.read_exact(&mut [0; 8]).and_then(|()| event.write_all(&one)).is_ok() && watch.wait(Some(2000)).len() == 1
    });
    report.check_eq(cycles.count(), 100, "a hundred events one after another are all reported");
    watch.remove(event.as_raw_fd()).expect("epoll_ctl");
    watch.add(reader.as_raw_fd(), POLL_IN | EDGE, 8).expect("epoll_ctl");
    for what in ["the first byte in a pipe is reported", "...and one after a read that nobody saw"] {
        writer.write_all(b"x").expect("a byte");
        report.check_eq(watch.wait(Some(2000)), [(POLL_IN, 8)], what);
        reader.read_exact(&mut [0]).expect("a byte");
    }
    check_arrivals(&mut report);
    check_ends(&mut report);
    report.finish()
}
