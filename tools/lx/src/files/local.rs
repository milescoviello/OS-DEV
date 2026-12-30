use std::ffi::c_int;
use std::fs::{self, File, Permissions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{SocketAddr, UnixDatagram, UnixListener, UnixStream};
use std::path::Path;

use super::pipes::{ends, pair};
use super::sockets::{
    ECONNREFUSED, STREAM, bind_to_any_name, bind_to_bytes, new_socket_of, receive_in_parts, send, send_two_files,
};
use crate::linux::*;
use crate::report::Report;
use crate::signals::{IGNORE, PIPE, set_action};

const FOLDER: &str = "/tmp/lxlocal";

const LOCAL: c_int = 1;
const DATAGRAMS: c_int = 2;
const PACKETS: c_int = 5;
const PEEKS: c_int = 2;
const WAS_CUT: c_int = 0x20;
const WHOLE_LENGTH: c_int = 0x20;
const JUST_TRIES: c_int = 0x40;

fn check_borders(report: &mut Report, kind: c_int, name: &str) {
    let [one, other] = pair(kind);
    for text in [&b"first"[..], b"second one", b"third"] {
        send(&one, text, None).expect("a message");
    }
    let read = |rooms: [usize; 2], flags| {
        let mut room = [0; 64];
        let (start, rest) = room.split_at_mut(rooms[0]);
        let found = receive_in_parts(&other, [start, &mut rest[..rooms[1]]], flags)?;
        let len = found.len.min(rooms[0] + rooms[1]);
        Ok((found.len, found.flags & WAS_CUT != 0, String::from_utf8_lossy(&room[..len]).into_owned()))
    };
    let message = |len, is_cut, text: &str| Ok((len, is_cut, text.to_string()));
    report.check_eq(read([20, 0], PEEKS), message(5, false, "first"), format_args!("{name}: a look takes nothing"));
    report.check_eq(read([2, 20], 0), message(5, false, "first"), "...a message goes into several parts");
    let cut = read([3, 3], WHOLE_LENGTH);
    report.check_eq(cut, message(10, true, "second"), "...one that is too long is cut, and says so");
    report.check_eq(read([20, 0], 0), message(5, false, "third"), "...and what was cut off is gone");
    report.check_eq(read([20, 0], JUST_TRIES), Err(EAGAIN), "...then there is nothing more");
}

fn check_files(report: &mut Report) {
    let [one, other] = pair(PACKETS);
    let (stream, stream_end) = UnixStream::pair().expect("a pair");
    let texts =
        [("packets", one.as_raw_fd(), other.as_raw_fd()), ("a stream", stream.as_raw_fd(), stream_end.as_raw_fd())];
    for (name, from, to) in texts {
        let path = format!("{FOLDER}/{name}");
        fs::write(&path, name).expect("a file");
        let file = File::open(&path).expect("the file");
        send(&from, b"request/some/path", Some(file.as_fd())).expect("a message");
        send(&from, b"next", None).expect("a message");
        let (mut start, mut rest) = ([0; 7], [0; 50]);
        let found = receive_in_parts(&to, [&mut start, &mut rest], 0).expect("a message");
        let mut text = String::new();
        let has_file =
            found.files.into_iter().next().is_some_and(|file| File::from(file).read_to_string(&mut text).is_ok());
        let is_right = start == *b"request" && rest[..10] == *b"/some/path" && has_file && text == name;
        report
            .check(is_right, format_args!("a file comes with all parts of its message through {name}: {}", found.len));
    }
}

fn check_two_files(report: &mut Report) {
    let one_file = File::open("/dev/zero").expect("/dev/zero");
    let (stream, stream_end) = UnixStream::pair().expect("a pair");
    let [one, other] = pair(PACKETS);
    let found = [(stream.as_fd(), stream_end.as_fd()), (one.as_fd(), other.as_fd())].map(|(from, to)| {
        send_two_files(&from, [one_file.as_fd(); 2]).expect("a message");
        receive_in_parts(&to, [&mut [0; 9], &mut []], 0).map(|found| (found.len, found.files.len()))
    });
    report.check_eq(found, [Ok((3, 2)); 2], "files in two control messages arrive together");
}

fn check_any_name(report: &mut Report) {
    let sockets = [(); 2].map(|()| UnixDatagram::unbound().expect("a socket"));
    let names = sockets.each_ref().map(|socket| {
        bind_to_any_name(socket).expect("bind");
        socket.local_addr().expect("getsockname").as_abstract_name().map(<[u8]>::to_vec).unwrap_or_default()
    });
    let are_right = names.iter().all(|name| name.len() == 5 && name.iter().all(u8::is_ascii_hexdigit));
    report.check(are_right && names[0] != names[1], "a socket that wants any name gets one of its own");
}

fn check_end(report: &mut Report) {
    const EPIPE: i32 = 32;
    set_action(PIPE, IGNORE, 0, 0).expect("SIGPIPE");
    let [one, other] = pair(PACKETS);
    send(&one, b"last", None).expect("a message");
    drop(one);
    let mut room = [0; 9];
    let found = [0; 2].map(|_| receive_in_parts(&other, [&mut room, &mut []], 0).map(|found| found.len));
    report.check_eq(found, [Ok(4), Ok(0)], "packets end after the last one when the other side is gone");
    report.check_eq(send(&other, b"x", None), Err(EPIPE), "...and nothing can be sent");
}

fn path_of(address: &SocketAddr) -> Option<&Path> {
    address.as_pathname()
}

fn check_names(report: &mut Report) {
    let [server_path, client_path] = ["server", "client"].map(|name| Path::new(FOLDER).join(name));
    let server = UnixDatagram::bind(&server_path).expect("a server");
    let client = UnixDatagram::bind(&client_path).expect("a client");
    client.send_to(b"hello", &server_path).expect("a datagram");
    let mut room = [0; 20];
    let (len, from) = server.recv_from(&mut room).expect("a datagram");
    report.check(
        room[..len] == *b"hello" && path_of(&from) == Some(&client_path),
        "a datagram has the name of its sender",
    );
    server.send_to_addr(b"back", &from).expect("an answer");
    client.connect(&server_path).expect("connect");
    let peer = client.peer_addr().expect("the peer");
    report.check(
        client.recv(&mut room).ok() == Some(4) && path_of(&peer) == Some(&server_path),
        "...which can be answered",
    );
    drop(server);
    let refused = client.send(b"x").expect_err("nobody is there").raw_os_error();
    report.check_eq(refused, Some(ECONNREFUSED), "...until it is gone");
    let error = client.send_to(b"x", format!("{FOLDER}/none")).expect_err("no such file").kind();
    report.check_eq(error, ErrorKind::NotFound, "...and a name that is not there is not found");
}

fn check_names_without_files(report: &mut Report) {
    let address = SocketAddr::from_abstract_name(b"lxlocal\0with a zero").expect("a name");
    let server = UnixListener::bind_addr(&address).expect("a server");
    let taken = UnixListener::bind_addr(&address).expect_err("the name is taken").kind();
    report.check_eq(taken, ErrorKind::AddrInUse, "a name without a file belongs to one socket");
    let mut client = UnixStream::connect_addr(&address).expect("connect");
    client.write_all(b"hello").expect("write");
    let (mut accepted, _) = server.accept().expect("accept");
    let mut room = [0; 5];
    accepted.read_exact(&mut room).expect("read");
    let names = [accepted.local_addr(), client.peer_addr(), server.local_addr()]
        .map(|found| found.is_ok_and(|found| found.as_abstract_name() == address.as_abstract_name()));
    report.check(room == *b"hello" && names == [true; 3], format_args!("...and both sides know it: {names:?}"));
    report.check(client.local_addr().is_ok_and(|own| own.is_unnamed()), "...but the one that called has none");
    let caller = UnixStream::connect_addr(&address).expect("connect");
    bind_to_any_name(&caller).expect("bind");
    let (accepted, from) = server.accept().expect("accept");
    let own = caller.local_addr().expect("getsockname");
    let found = [Some(from), accepted.peer_addr().ok()]
        .map(|found| found.is_some_and(|found| found.as_abstract_name() == own.as_abstract_name()));
    report.check(own.as_abstract_name().is_some() && found == [true; 2], "...until it takes one");
    let mail = SocketAddr::from_abstract_name(b"lxlocal mail").expect("a name");
    let (box_of_server, sender) =
        (UnixDatagram::bind_addr(&mail).expect("a server"), UnixDatagram::unbound().expect("a client"));
    sender.send_to_addr(b"note", &mail).expect("a datagram");
    let (len, from) = box_of_server.recv_from(&mut room).expect("a datagram");
    report.check(room[..len] == *b"note" && from.is_unnamed(), "...also for datagrams, from one without a name");
}

unsafe extern "C" {
    fn umask(mask: u32) -> u32;
}

fn check_modes(report: &mut Report) {
    let mode = |path: &str| fs::metadata(path).map(|facts| facts.permissions().mode() & 0o7777).ok();
    let path = format!("{FOLDER}/usual");
    // SAFETY: the call takes a number only.
    let before = unsafe { umask(0o27) };
    let _server = UnixListener::bind(&path).expect("a server");
    // SAFETY: as above.
    unsafe { umask(before) };
    report.check_eq(mode(&path), Some(0o750), "the file of a socket has the usual mode without what umask takes");
    let path = format!("{FOLDER}/private");
    let socket = new_socket_of(LOCAL, STREAM);
    let file = File::from(socket.try_clone().expect("a copy"));
    file.set_permissions(Permissions::from_mode(0o600)).expect("fchmod");
    let name = [&(LOCAL as u16).to_ne_bytes()[..], path.as_bytes(), &[0]].concat();
    bind_to_bytes(&socket, &name).expect("bind");
    report.check_eq(mode(&path), Some(0o600), "...or the one that the socket got before");
}

fn check_resets(report: &mut Report) {
    const ECONNRESET: i32 = 104;
    let error = |stream: &UnixStream| stream.take_error().expect("SO_ERROR").and_then(|error| error.raw_os_error());
    let (mut one, mut other) = UnixStream::pair().expect("a pair");
    one.write_all(b"never read").expect("write");
    other.write_all(b"read").expect("write");
    drop(other);
    let mut room = [0; 4];
    one.read_exact(&mut room).expect("read");
    let read = [(); 2].map(|()| one.read(&mut room).map_err(|error| error.raw_os_error()));
    report.check_eq(read, [Err(Some(ECONNRESET)), Ok(0)], "who leaves without reading everything resets");
    let path = format!("{FOLDER}/gone");
    let server = UnixListener::bind(&path).expect("a server");
    let client = UnixStream::connect(&path).expect("connect");
    let early = error(&client);
    drop(server);
    let errors = [early, error(&client), error(&client)];
    report.check_eq(errors, [None, Some(ECONNRESET), None], "...and so does a server that never took the client");
}

fn check_packets_in_pipes(report: &mut Report) {
    const KEEPS_PACKETS: i32 = 0x4000;
    let path = format!("{FOLDER}/appended");
    fs::write(&path, "0123").expect("a file");
    let mut file = File::options().write(true).open(&path).expect("the file");
    control(file.as_raw_fd(), F_SETFL, 0x400).expect("O_APPEND");
    file.write_all(b"45").expect("write");
    let is_set = control(file.as_raw_fd(), F_GETFL, 0).expect("F_GETFL") & 0x400 != 0;
    control(file.as_raw_fd(), F_SETFL, 0).expect("no O_APPEND");
    file.seek(SeekFrom::Start(0)).expect("lseek");
    file.write_all(b"X").expect("write");
    let text = fs::read_to_string(&path).expect("the text");
    report.check_eq((is_set, &text[..]), (true, "X12345"), "F_SETFL turns O_APPEND on and off");
    let [mut from, mut to] = ends(false, KEEPS_PACKETS | O_NONBLOCK);
    for text in [&b"first one"[..], b"second", &[7; 5000]] {
        to.write_all(text).expect("write");
    }
    let mut room = [0; 6000];
    let mut read = |most: usize| from.read(&mut room[..most]).map_err(|error| error.kind());
    let lens = [read(5), read(6000), read(6000), read(6000), read(6000)];
    let wanted = [Ok(5), Ok(6), Ok(4096), Ok(904), Err(ErrorKind::WouldBlock)];
    report.check_eq(lens, wanted, "a pipe with O_DIRECT keeps what was written apart");
    let count = std::iter::repeat_with(|| to.write(b"x")).take(100).take_while(Result::is_ok).count();
    report.check_eq(count, 16, "...and has 16 places");
    let [mut from, mut to] = ends(false, O_NONBLOCK);
    let flags = control(to.as_raw_fd(), F_GETFL, 0).expect("F_GETFL");
    control(to.as_raw_fd(), F_SETFL, (flags | KEEPS_PACKETS) as usize).expect("F_SETFL");
    for text in [&b"before"[..], b"after"] {
        to.write_all(text).expect("write");
    }
    let changed = [&from, &to].map(|end| control(end.as_raw_fd(), F_GETFL, 0).expect("F_GETFL") & KEEPS_PACKETS != 0);
    let lens = [(); 2].map(|()| from.read(&mut room).ok());
    report.check_eq((changed, lens), ([false, true], [Some(6), Some(5)]), "F_SETFL makes one of a usual pipe");
}

pub fn lxlocal(_: &[String]) -> i32 {
    let mut report = Report::new("LXLOCAL");
    _ = fs::remove_dir_all(FOLDER);
    fs::create_dir_all(FOLDER).expect(FOLDER);
    check_borders(&mut report, PACKETS, "packets");
    check_borders(&mut report, DATAGRAMS, "datagrams");
    check_files(&mut report);
    check_two_files(&mut report);
    check_end(&mut report);
    check_names(&mut report);
    check_names_without_files(&mut report);
    check_any_name(&mut report);
    check_modes(&mut report);
    check_resets(&mut report);
    check_packets_in_pipes(&mut report);
    fs::remove_dir_all(FOLDER).expect(FOLDER);
    report.finish()
}
