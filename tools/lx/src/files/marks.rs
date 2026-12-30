use std::ffi::c_int;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener, TcpStream, UdpSocket};
use std::time::Duration;

use super::sockets::{
    GENERAL, STREAM, bytes_of, connect, new_socket, option, receive_side_data, send_with_number, set_bytes, set_option,
};
use crate::linux::EINVAL;
use crate::report::Report;

const IP: c_int = 0;
const IP_6: c_int = 41;
const TCP: c_int = 6;
const SERVICE: c_int = 1;
const HOPS: c_int = 2;
const LARGEST_SEGMENT: c_int = 2;
const WAITS_FOR_MORE: c_int = 3;
const TIME_UNTIL_QUESTION: c_int = 4;
const CONTROL: c_int = 13;
const HERE: (Ipv4Addr, u16) = (Ipv4Addr::LOCALHOST, 0);

fn number(value: i32) -> Vec<u8> {
    value.to_ne_bytes().to_vec()
}

fn check_datagrams(report: &mut Report) {
    const WANTS_HOPS: c_int = 12;
    const WANTS_SERVICE: c_int = 13;
    let [from, to] = [(); 2].map(|()| UdpSocket::bind(HERE).expect("a socket"));
    from.connect(to.local_addr().expect("getsockname")).expect("connect");
    for wish in [WANTS_HOPS, WANTS_SERVICE] {
        set_option(&to, IP, wish, 1).expect("a wish");
    }
    from.send(b"x").expect("send");
    let marks = |hops, service| Ok(vec![((IP, HOPS), number(hops)), ((IP, SERVICE), vec![service])]);
    report.check_eq(receive_side_data(&to), marks(64, 0), "a datagram may take 64 hops");
    set_option(&from, IP, HOPS, 33).expect("IP_TTL");
    set_option(&from, IP, SERVICE, 0x48).expect("IP_TOS");
    from.send(b"x").expect("send");
    report.check_eq(receive_side_data(&to), marks(33, 0x48), "...or as many as the program says");
    report.check_eq(send_with_number(&from, IP, SERVICE, 2), Ok(1), "a single one can differ");
    report.check_eq(receive_side_data(&to), marks(33, 2), "...and does");
    let wrong = [0, 256, -2].map(|hops| set_option(&from, IP, HOPS, hops));
    report.check_eq(wrong, [Err(EINVAL); 3], "no hops, too many and fewer than none are refused");
    set_option(&from, IP, HOPS, -1).expect("IP_TTL");
    report.check_eq(option(&from, IP, HOPS), Ok(64), "-1 stands for the usual number");
    set_bytes(&from, IP, HOPS, &[9]).expect("IP_TTL");
    report.check_eq(bytes_of(&from, IP, HOPS, 1), Ok(vec![9]), "one byte is enough for it");
}

fn check_datagrams_of_6(report: &mut Report) {
    let [wants_place, place, hops, wants_hops, sent_hops, wants_class, class] = [49, 50, 16, 51, 52, 66, 67];
    let [from, to] = [(); 2].map(|()| UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).expect("a socket"));
    from.connect(to.local_addr().expect("getsockname")).expect("connect");
    for wish in [wants_place, wants_hops, wants_class] {
        set_option(&to, IP_6, wish, 1).expect("a wish");
    }
    set_option(&from, IP_6, hops, 21).expect("IPV6_UNICAST_HOPS");
    set_option(&from, IP_6, class, 0x50).expect("IPV6_TCLASS");
    from.send(b"x").expect("send");
    let mut found = receive_side_data(&to).expect("recvmsg");
    found.sort();
    let own = [&Ipv6Addr::LOCALHOST.octets()[..], &number(1)].concat();
    let wanted = [((IP_6, place), own), ((IP_6, sent_hops), number(21)), ((IP_6, class), number(0x50))];
    report.check_eq(found, wanted.to_vec(), "IPv6 has options of its own for that");
}

fn check_refusals(report: &mut Report, here: IpAddr) {
    let gone = UdpSocket::bind((here, 0)).and_then(|socket| socket.local_addr()).expect("a port");
    let [alone, asks] = [(); 2].map(|()| UdpSocket::bind((here, 0)).expect("a socket"));
    asks.connect(gone).expect("connect");
    asks.set_read_timeout(Some(Duration::from_secs(5))).expect("SO_RCVTIMEO");
    asks.send(b"hello").expect("send");
    let mut room = [0; 8];
    let kind = |answer: std::io::Result<usize>| answer.map_err(|error| error.kind());
    let refused = Err(ErrorKind::ConnectionRefused);
    report.check_eq(kind(asks.recv(&mut room)), refused, format_args!("nobody is at that port of {here}"));
    asks.send(b"hello").expect("send");
    report.check_eq(kind(asks.send(b"hello")), refused, "...which the next message hears as well");
    asks.send(b"hello").expect("send");
    let error = || asks.take_error().expect("SO_ERROR").map(|error| error.kind());
    report.check_eq([error(), error()], [Some(ErrorKind::ConnectionRefused), None], "...or who asks for the error");
    let peer = UdpSocket::bind(gone).expect("the port is free");
    asks.send(b"hello").expect("send");
    report.check_eq(kind(peer.recv(&mut room)), Ok(5), "...until somebody is there");
    alone.send_to(b"hello", (here, 9)).expect("sendto");
    alone.set_nonblocking(true).expect("F_SETFL");
    report.check_eq(kind(alone.recv(&mut room)), Err(ErrorKind::WouldBlock), "without a peer nothing is refused");
}

fn check_segments(report: &mut Report) {
    let server = TcpListener::bind(HERE).expect("a server");
    let to = server.local_addr().expect("getsockname");
    set_option(&server, TCP, TIME_UNTIL_QUESTION, 77).expect("TCP_KEEPIDLE");
    let socket = new_socket(STREAM);
    report.check_eq(option(&socket, IP, 14), Err(107), "without a peer there is no path to measure");
    set_option(&socket, TCP, LARGEST_SEGMENT, 500).expect("TCP_MAXSEG");
    connect(&socket, to).expect("connect");
    let mut client = TcpStream::from(socket);
    let largest = option(&client, TCP, LARGEST_SEGMENT).expect("TCP_MAXSEG");
    report.check((400..=500).contains(&largest), format_args!("segments are as small as wanted: {largest}"));
    report.check_eq(option(&client, IP, 14), Ok(65_535), "the way inside the computer takes large packets");
    let (mut there, _) = server.accept().expect("accept");
    set_option(&server, TCP, LARGEST_SEGMENT, 700).expect("TCP_MAXSEG");
    let other = TcpStream::connect(to).expect("connect");
    let largest = option(&other, TCP, LARGEST_SEGMENT).expect("TCP_MAXSEG");
    report.check((600..=700).contains(&largest), format_args!("...also when the server wants that: {largest}"));
    drop((other, server));
    report.check_eq(
        option(&there, TCP, TIME_UNTIL_QUESTION),
        Ok(77),
        "a client's socket has the options of the server",
    );
    client.write_all(&[7; 5000]).expect("write");
    let mut room = [0; 5000];
    there.read_exact(&mut room).expect("read");
    report.check(room == [7; 5000], "...and all bytes come through in small segments");

    set_option(&client, TCP, WAITS_FOR_MORE, 1).expect("TCP_CORK");
    client.write_all(b"held").expect("write");
    there.set_nonblocking(true).expect("F_SETFL");
    std::thread::sleep(Duration::from_millis(30));
    let early = there.read(&mut room).map_err(|error| error.kind());
    report.check_eq(early, Err(ErrorKind::WouldBlock), "TCP_CORK holds a rest back");
    there.set_nonblocking(false).expect("F_SETFL");
    set_option(&client, TCP, WAITS_FOR_MORE, 0).expect("TCP_CORK");
    report.check_eq(there.read(&mut room).ok(), Some(4), "...until it is taken away");
    set_option(&client, TCP, WAITS_FOR_MORE, 1).expect("TCP_CORK");
    client.write_all(b"late").expect("write");
    report.check_eq(there.read(&mut room).ok(), Some(4), "...or for a fifth of a second");
}

fn check_names(report: &mut Report) {
    const ENOENT: i32 = 2;
    let socket = new_socket(STREAM);
    let name = bytes_of(&socket, TCP, CONTROL, 16).expect("TCP_CONGESTION");
    let text = name.split(|&byte| byte == 0).next().unwrap_or_default();
    report.check(!text.is_empty(), format_args!("the way against congestion has a name: {}", text.escape_ascii()));
    let set = [text, b"nosuchway"].map(|name| set_bytes(&socket, TCP, CONTROL, name));
    report.check_eq(set, [Ok(0), Err(ENOENT)], "...which can be asked for, and others are not there");
    let wrong = [(TCP, TIME_UNTIL_QUESTION, 0), (TCP, 6, 128), (TCP, LARGEST_SEGMENT, 10), (IP, SERVICE, 256)]
        .map(|(level, option, value)| set_option(&socket, level, option, value).is_ok());
    report.check_eq(wrong, [false, false, false, true], "times, counts and sizes that make no sense are refused");
    set_option(&socket, GENERAL, 12, 5).expect("SO_PRIORITY");
    report.check_eq(option(&socket, GENERAL, 12), Ok(5), "SO_PRIORITY reads back");
}

pub fn lxmarks(_: &[String]) -> i32 {
    let mut report = Report::new("LXMARKS");
    check_datagrams(&mut report);
    check_datagrams_of_6(&mut report);
    check_refusals(&mut report, Ipv4Addr::LOCALHOST.into());
    check_refusals(&mut report, Ipv6Addr::LOCALHOST.into());
    check_segments(&mut report);
    check_names(&mut report);
    report.finish()
}
