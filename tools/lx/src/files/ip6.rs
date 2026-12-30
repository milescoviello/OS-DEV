use std::ffi::c_int;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::fd::{AsRawFd, OwnedFd};

use super::addresses::EADDRNOTAVAIL;
use super::sockets::{DATAGRAM, STREAM, bind_to_bytes, new_socket_of, set_option};
use crate::linux::EINVAL;
use crate::report::Report;

const INTERNET_6: c_int = 10;
const LEVEL_6: c_int = 41;
const ONLY_6: c_int = 26;
const HERE: Ipv6Addr = Ipv6Addr::LOCALHOST;
const HERE_4: Ipv4Addr = Ipv4Addr::LOCALHOST;
const EVERYWHERE: Ipv6Addr = Ipv6Addr::UNSPECIFIED;

unsafe extern "C" {
    fn listen(socket: c_int, count: c_int) -> c_int;
}

fn bind(socket: &OwnedFd, at: Ipv6Addr, port: u16) -> Result<(), i32> {
    let mut address = [0; 28];
    address[..2].copy_from_slice(&(INTERNET_6 as u16).to_ne_bytes());
    address[2..4].copy_from_slice(&port.to_be_bytes());
    address[8..24].copy_from_slice(&at.octets());
    bind_to_bytes(socket, &address).map(|_| ())
}

fn server_of_6_only(port: u16) -> Result<TcpListener, i32> {
    let socket = new_socket_of(INTERNET_6, STREAM);
    set_option(&socket, LEVEL_6, ONLY_6, 1).expect("IPV6_V6ONLY");
    bind(&socket, EVERYWHERE, port)?;
    // SAFETY: the call takes numbers only.
    assert_eq!(unsafe { listen(socket.as_raw_fd(), 5) }, 0, "listen");
    Ok(socket.into())
}

fn port_of(server: &TcpListener) -> u16 {
    server.local_addr().expect("getsockname").port()
}

fn talk(server: &TcpListener, to: impl Into<IpAddr>) -> Result<[SocketAddr; 4], ErrorKind> {
    let mut client = TcpStream::connect((to.into(), port_of(server))).map_err(|error| error.kind())?;
    let (mut accepted, from) = server.accept().expect("accept");
    client.write_all(b"six").expect("write");
    let mut room = [0; 3];
    accepted.read_exact(&mut room).expect("read");
    assert_eq!(&room, b"six");
    let ends = [client.peer_addr(), accepted.local_addr(), client.local_addr()].map(|end| end.expect("a name"));
    Ok([ends[0], ends[1], ends[2], from])
}

fn check_servers(report: &mut Report) {
    let server = TcpListener::bind((HERE, 0)).expect("a server");
    let there = SocketAddr::from((HERE, port_of(&server)));
    let ends = talk(&server, HERE);
    let is_right = ends.is_ok_and(|[to, own, client, from]| to == there && own == there && client == from);
    report.check(is_right, format_args!("a server at ::1 has clients: {ends:?}"));
    report.check_eq(talk(&server, HERE_4), Err(ErrorKind::ConnectionRefused), "...but not through 127.0.0.1");
    let table = std::fs::read_to_string("/proc/net/tcp6").expect("/proc/net/tcp6");
    let line = format!(": 00000000000000000000000001000000:{:04X} {}:0000 0A ", there.port(), "0".repeat(32));
    report.check(table.contains(&line), "...and /proc/net/tcp6 shows it");

    let server = TcpListener::bind((HERE_4, 0)).expect("a server");
    report.check_eq(talk(&server, HERE), Err(ErrorKind::ConnectionRefused), "::1 does not lead to 127.0.0.1");
    let server = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).expect("a server");
    report.check_eq(talk(&server, HERE), Err(ErrorKind::ConnectionRefused), "...nor to 0.0.0.0");

    let server = TcpListener::bind((EVERYWHERE, 0)).expect("a server");
    let port = port_of(&server);
    report.check_eq(server.local_addr().ok(), Some((EVERYWHERE, port).into()), "a server at :: says so");
    report.check(talk(&server, HERE).is_ok_and(|[_, _, _, from]| from.ip() == HERE), "...it has clients from ::1");
    let mapped = HERE_4.to_ipv6_mapped();
    let ends = talk(&server, HERE_4);
    let is_right = ends.is_ok_and(|[_, own, _, from]| own == (mapped, port).into() && from.ip() == mapped);
    report.check(is_right, format_args!("...and from 127.0.0.1: {ends:?}"));
    let taken = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).map(|_| ()).map_err(|error| error.kind());
    report.check_eq(taken, Err(ErrorKind::AddrInUse), "...whose port it has as well");
}

fn check_only_6(report: &mut Report) {
    let old = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).expect("a server");
    let new = server_of_6_only(port_of(&old));
    report.check(new.is_ok(), format_args!("a server for IPv6 only shares the port of another: {new:?}"));
    let Ok(new) = new else { return };
    let from = |server, to: IpAddr| talk(server, to).map(|[_, _, _, from]| from.ip());
    report.check_eq(from(&old, HERE_4.into()), Ok(HERE_4.into()), "...one has the clients of 127.0.0.1");
    report.check_eq(from(&new, HERE.into()), Ok(HERE.into()), "...the other those of ::1");
    let late = set_option(&new, LEVEL_6, ONLY_6, 0);
    report.check_eq(late, Err(EINVAL), "...and that cannot be changed later");
}

fn check_datagrams(report: &mut Report) {
    let [server, client] = [EVERYWHERE, HERE].map(|at| UdpSocket::bind((at, 0)).expect("a socket"));
    let port = server.local_addr().expect("getsockname").port();
    client.send_to(b"note", (HERE, port)).expect("sendto");
    let mut room = [0; 8];
    let found = server.recv_from(&mut room).expect("recvfrom");
    report.check_eq(found, (4, client.local_addr().expect("getsockname")), "datagrams go through ::1");
    server.send_to(b"answer", found.1).expect("sendto");
    report.check_eq(client.recv_from(&mut room).expect("recvfrom"), (6, (HERE, port).into()), "...and back");
    let old = UdpSocket::bind((HERE_4, 0)).expect("a socket");
    old.send_to(b"old", (HERE_4, port)).expect("sendto");
    let from = server.recv_from(&mut room).expect("recvfrom").1;
    report.check_eq(from.ip(), IpAddr::from(HERE_4.to_ipv6_mapped()), "...also from 127.0.0.1");
    server.send_to(b"answer", from).expect("sendto");
    report.check_eq(old.recv_from(&mut room).expect("recvfrom").0, 6, "...which gets its answer");

    let unbound = new_socket_of(INTERNET_6, DATAGRAM);
    let error = bind(&unbound, Ipv6Addr::new(0x2001, 0xDB8, 0, 0, 0, 0, 0, 1), 0);
    report.check_eq(error, Err(EADDRNOTAVAIL), "the address of another computer is not here");
}

pub fn lxip6(_: &[String]) -> i32 {
    let mut report = Report::new("LXIP6");
    check_servers(&mut report);
    check_only_6(&mut report);
    check_datagrams(&mut report);
    let table = std::fs::read_to_string("/proc/net/if_inet6").expect("/proc/net/if_inet6");
    let has_own = table.lines().any(|line| line.starts_with(&format!("{:032x} 01 80 10 80", 1)));
    report.check(has_own, "/proc/net/if_inet6 has the address");
    report.finish()
}
