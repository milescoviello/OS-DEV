use core::ffi::c_int;

use net::Address;
use net::wire::Marks;
use tls::Peer;

use super::{Arguments, calls};
use crate::descriptors::socket_programs as sockets;
use crate::descriptors::{code, transfer};
use crate::net::{self as network, datagrams, http, names, programs, secure, server, websocket};
use crate::user;

type Place = [u8; 6];

const PORT_LEAST: usize = 4;
const REQUEST_WAIT_MS: u64 = 3000;

fn place(a: &Arguments, at: usize) -> Option<(Address, u16)> {
    let [n1, n2, n3, n4, low, high] = a.read::<Place>(at)?;
    Some((Address([n1, n2, n3, n4]), u16::from_le_bytes([low, high])))
}

fn packed((Address([a, b, c, d]), port): (Address, u16)) -> Place {
    let [low, high] = port.to_le_bytes();
    [a, b, c, d, low, high]
}

fn send_datagram(a: &Arguments) -> Option<()> {
    let to = a.read::<[u8; PORT_LEAST]>(0)?;
    let ports = a.word(1) as u32;
    let data = a.input(2, a.small_len(3)?)?;
    (data.len() <= programs::LONGEST_DATAGRAM).then_some(())?;
    // The receiver has no socket that says so, and can be the same program after this call.
    datagrams::expect_a_receiver((ports >> 16) as u16);
    datagrams::send(Address(to), (ports >> 16) as u16, ports as u16, &data)
}

fn receive_datagram(a: &Arguments) -> Option<usize> {
    const WAIT_MS: u64 = 2000;
    let room = a.small_len(2)?;
    a.can_fill(1, room)?;
    if a.has(3) {
        a.can_write::<Place>(3)?;
    }
    let datagram = datagrams::receive(a.word(0) as u16, WAIT_MS)?;
    let len = datagram.data.len().min(room);
    user::write(a.word(1), &datagram.data[..len]).then_some(())?;
    a.write_if_wanted(3, packed((datagram.from, datagram.from_port)))?;
    Some(len)
}

fn receive_from(a: &Arguments) -> Option<i64> {
    let room = a.small_len(2)?;
    a.can_fill(1, room)?;
    if a.has(3) {
        a.can_write::<Place>(3)?;
    }
    match transfer::receive_datagram(a.int(0), true, false) {
        Ok(datagram) => {
            let len = datagram.data.len().min(room);
            user::write(a.word(1), &datagram.data[..len]).then_some(())?;
            a.write_if_wanted(3, packed((datagram.from, datagram.from_port)))?;
            Some(len as i64)
        }
        Err(refusal) => Some(code(Err(refusal))),
    }
}

fn send_to(a: &Arguments) -> Option<i64> {
    let from = sockets::inbox_to_send_from(a.int(0))?;
    Some(code(transfer::send_to(from, place(a, 1)?, Marks::USUAL, &a.input(2, a.small_len(3)?)?)))
}

fn option_value(a: &Arguments) -> Option<()> {
    a.can_write::<c_int>(3)?;
    a.write(3, sockets::option_value(a.int(0), a.int(1), a.int(2))?)?;
    a.write_if_wanted(4, size_of::<c_int>() as c_int)
}

fn print_settings(a: &Arguments) -> Option<usize> {
    const LEAST: usize = 128;
    let room = a.small_len(1).filter(|&room| room >= LEAST)?;
    let (own, gateway, name_server) = network::addresses();
    a.print(0, room, |out| {
        writeln!(out, "IP    {own}\nMAC   {}\nGW    {gateway}\nDNS   {name_server}", network::ShownMac(network::mac()))
    })
}

fn find_host(a: &Arguments) -> Option<()> {
    let room = a.small_len(2)?;
    a.can_fill(1, room)?;
    let address = names::find(&a.text(0)?)?;
    a.print(1, room, |out| writeln!(out, "{address}"))?;
    Some(())
}

fn read_page(a: &Arguments) -> Option<()> {
    let mut out = a.output(2, a.small_len(3)?)?;
    let answer = http::get(&a.text(0)?, &a.text(1)?, &mut out);
    out.give_all()?;
    answer.map(|_| ())
}

fn read_secure_page(a: &Arguments) -> Option<usize> {
    let mut out = a.output(2, a.small_len(3)?)?;
    let answer = secure::get(&a.text(0)?, &a.text(1)?, &mut out, &mut Peer::default());
    out.give_all()?;
    answer
}

fn open_websocket(a: &Arguments) -> Option<c_int> {
    a.can_write::<c_int>(1)?;
    let mut status = 0;
    let is_open = websocket::open(&a.text(0)?, &mut status).is_some();
    a.write(1, c_int::from(status))?;
    is_open.then_some(1)
}

fn talk_to_websocket(a: &Arguments) -> Option<usize> {
    let sent = a.input(1, a.small_len(2)?)?;
    let mut out = a.output(3, a.small_len(4).filter(|&len| len > 0)?)?;
    a.can_write::<c_int>(5)?;
    let mut count = 0;
    let written = websocket::exchange(&sent, &mut out, &mut count);
    out.give_all()?;
    a.write(5, count)?;
    written
}

fn serve_websocket(a: &Arguments) -> Option<c_int> {
    let mut last = a.output(1, a.small_len(2)?)?;
    a.can_write::<c_int>(3)?;
    let served = websocket::serve(a.word(0) as u16, &mut last);
    last.give_all()?;
    a.write(3, served.unwrap_or(0))?;
    served
}

fn serve_once(a: &Arguments) -> Option<usize> {
    let response = a.input(1, a.small_len(2)?)?;
    let mut request = a.output(3, a.small_len(4)?)?;
    let accepted = server::accept_request(a.word(0) as u16, &mut request, REQUEST_WAIT_MS);
    let is_given = request.give_all();
    let (stream, len) = accepted?;
    // A client that has gone away does not need the answer.
    _ = stream.write(&response);
    stream.close();
    is_given.map(|()| len)
}

fn accept_request(a: &Arguments) -> Option<usize> {
    let mut request = a.output(1, a.small_len(2)?)?;
    let accepted = server::accept_request(a.word(0) as u16, &mut request, REQUEST_WAIT_MS);
    let is_given = request.give_all();
    let (stream, len) = accepted?;
    server::serve(Some(stream));
    is_given.map(|()| len)
}

fn answer_request(a: &Arguments) -> Option<()> {
    let response = a.input(0, a.small_len(1)?)?;
    let sent = server::served().map(|stream| stream.write(&response));
    server::serve(None);
    sent.map(|_| ())
}

fn fetch_from_gateway(a: &Arguments) -> Option<usize> {
    let mut out = a.output(1, a.word(2) as u32 as usize)?;
    let len = programs::fetch_from_gateway(&a.text(0)?, &mut out);
    out.give_all()?;
    len
}

fn new_socket(family: c_int, kind: c_int) -> Option<c_int> {
    const ANY: c_int = 0;
    Some(sockets::open(family, kind, ANY)).filter(|&number| number >= 0)
}

calls! {
    SYS_ping INET waits |_a| => programs::ping_gateway()?;
    SYS_pinghost INET waits |a| => names::find(&a.text(0)?).and_then(programs::ping_three_times)?;
    SYS_dhcp INET waits |_a| => crate::net::lease::get()?;
    SYS_sntp INET waits |_a| => crate::net::clock::set_now()?;
    SYS_tftp INET waits |a| => fetch_from_gateway(a)?;
    SYS_resolve INET waits |a| => find_host(a)?;
    SYS_netinfo INET |a| => print_settings(a)?;
    SYS_http INET waits |a| => read_page(a)?;
    SYS_https INET waits |a| => read_secure_page(a)?;
    SYS_ws_open INET waits |a| => open_websocket(a)?;
    SYS_ws_exchange INET waits |a| => talk_to_websocket(a)?;
    SYS_ws_serve INET waits |a| => serve_websocket(a)?;
    SYS_udp_send NOTHING waits |a| => send_datagram(a)?;
    SYS_udp_recv NOTHING waits |a| => receive_datagram(a)?;
    SYS_raw_send NOTHING waits |a| => programs::send_raw(&a.input(0, a.small_len(1)?)?)?;
    SYS_raw_recv NOTHING waits |a| => a.fill(0, a.small_len(1)?, |out| programs::receive_raw(out, 2000))?;
    SYS_tcp_serve INET waits |a| => serve_once(a)?;
    SYS_tcp_accept INET waits |a| => accept_request(a)?;
    SYS_tcp_respond INET waits |a| => answer_request(a)?;
    SYS_socket NOTHING |a| => new_socket(a.int(0), a.int(1))?;
    SYS_sock_bind NOTHING |a| => sockets::send_from(a.int(0), a.int(1));
    SYS_sendto NOTHING waits |a| => send_to(a)?;
    SYS_recvfrom NOTHING waits |a| => receive_from(a)?;
    SYS_connect NOTHING waits |a| => sockets::connect(a.int(0), place(a, 1)?).ok()?;
    SYS_setsockopt NOTHING |a| => sockets::set_number_option(a.int(0), a.int(1), a.int(2), a.read::<c_int>(3)?);
    SYS_getsockopt NOTHING |a| => option_value(a)?;
    SYS_getsockname NOTHING |a| => { a.can_write::<Place>(1)?; a.write(1, packed(sockets::own_place(a.int(0))?))? };
    SYS_getpeername NOTHING |a| => { a.can_write::<Place>(1)?; a.write(1, packed(sockets::peer(a.int(0))?))? };
}
