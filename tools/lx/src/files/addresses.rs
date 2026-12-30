use std::ffi::c_int;
use std::io::ErrorKind::WouldBlock;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::fd::OwnedFd;

use super::sockets::{
    DATAGRAM, GENERAL, REUSE_ADDRESS, STREAM, bind, connect, connect_to_nobody, new_socket, set_option,
};
use crate::linux::EINVAL;
use crate::report::Report;

const EADDRINUSE: i32 = 98;
pub const EADDRNOTAVAIL: i32 = 99;
const HERE: Ipv4Addr = Ipv4Addr::LOCALHOST;
const EVERYWHERE: Ipv4Addr = Ipv4Addr::UNSPECIFIED;
const ELSEWHERE: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

fn bound(kind: c_int, at: (Ipv4Addr, u16), is_shared: bool) -> Result<OwnedFd, i32> {
    let socket = new_socket(kind);
    set_option(&socket, GENERAL, REUSE_ADDRESS, is_shared.into()).expect("SO_REUSEADDR");
    bind(&socket, at.into()).map(|_| socket)
}

fn next(socket: &UdpSocket) -> Option<Vec<u8>> {
    let mut room = [0; 16];
    match socket.recv(&mut room) {
        Ok(len) => Some(room[..len].to_vec()),
        Err(error) if error.kind() == WouldBlock => None,
        Err(error) => panic!("recv: {error}"),
    }
}

fn check_names(report: &mut Report) {
    let early = bound(STREAM, (HERE, 0), false).expect("bind");
    report.check_eq(bind(&early, (HERE, 0).into()), Err(EINVAL), "a socket gets its address once");
    let place = TcpListener::from(early).local_addr().expect("getsockname");
    report.check(place.ip() == HERE && place.port() != 0, "port 0 becomes a real one before listen");
    let error = bound(STREAM, (ELSEWHERE, 0), false).err();
    report.check_eq(error, Some(EADDRNOTAVAIL), "the address of another computer is EADDRNOTAVAIL");
}

fn check_ports(report: &mut Report, server: &TcpListener, port: u16) {
    let table = std::fs::read_to_string("/proc/net/tcp").expect("/proc/net/tcp");
    let is_listed = table.contains(&format!(": 0100007F:{port:04X} 00000000:0000 0A "));
    report.check(is_listed, "/proc/net/tcp shows where a server listens");
    let datagrams = bound(DATAGRAM, (HERE, port), false);
    report.check(datagrams.is_ok(), "datagrams have ports of their own");
    let error = bound(DATAGRAM, (EVERYWHERE, port), true).err();
    report.check_eq(error, Some(EADDRINUSE), "a socket that does not share its port keeps it");
    drop(datagrams);
    let shared = [(); 2].map(|()| bound(DATAGRAM, (HERE, port), true));
    report.check(shared.iter().all(Result::is_ok), "two that share it both have it");
    let error = bound(STREAM, (EVERYWHERE, port), true).err();
    report.check_eq(error, Some(EADDRINUSE), "a server never shares its port");
    let client = TcpStream::from(bound(STREAM, (EVERYWHERE, 0), false).expect("bind"));
    let own = client.local_addr().expect("getsockname").port();
    connect(&client, (HERE, port).into()).expect("connect");
    let (_accepted, from) = server.accept().expect("accept");
    report.check(own != 0 && from == SocketAddr::from((HERE, own)), "a client keeps the port that it was given");
}

pub fn lxbind(_: &[String]) -> i32 {
    let mut report = Report::new("LXBIND");
    check_names(&mut report);
    let server = TcpListener::bind((HERE, 0)).expect("a server");
    let port = server.local_addr().expect("getsockname").port();
    check_ports(&mut report, &server, port);

    let [second, third] = [HERE, EVERYWHERE].map(|at| UdpSocket::bind((at, 0)).expect("a socket"));
    // Linux takes a port that it chose itself back from a socket that is connected to nobody.
    let first = UdpSocket::bind((HERE, port)).expect("a socket");
    let [to_first, to_second] = [&first, &second].map(|socket| socket.local_addr().expect("getsockname"));
    first.set_nonblocking(true).expect("F_SETFL");
    first.connect(to_second).expect("connect");
    third.send_to(b"third", to_first).expect("sendto");
    second.send_to(b"second", to_first).expect("sendto");
    let received = [next(&first), next(&first)];
    report.check_eq(received, [Some(b"second".to_vec()), None], "a connected socket hears only its peer");
    connect_to_nobody(&first).expect("connect");
    third.send_to(b"third", to_first).expect("sendto");
    report.check_eq(next(&first), Some(b"third".to_vec()), "...until it is connected to nobody");

    let outside = second.connect((ELSEWHERE, 53)).and_then(|()| third.connect((ELSEWHERE, 53)));
    let outside = outside.and_then(|()| third.local_addr()).map(|place| place.ip());
    let Ok(IpAddr::V4(outside)) = outside else {
        report.say(format_args!("without a network there is no second address: {outside:?}"));
        return report.finish();
    };
    report.check(TcpStream::connect((outside, port)).is_err(), "nobody reaches 127.0.0.1 through another address");
    report.check(bound(STREAM, (outside, port), false).is_ok(), "...where a second server can have the same port");
    let open = UdpSocket::bind((EVERYWHERE, 0)).expect("a socket");
    open.send_to(b"outside", (outside, to_first.port())).expect("sendto");
    open.send_to(b"inside", to_first).expect("sendto");
    let received = [next(&first), next(&first)];
    report.check_eq(received, [Some(b"inside".to_vec()), None], "...and no datagram comes from there");
    report.finish()
}
