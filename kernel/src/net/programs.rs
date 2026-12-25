use core::ffi::{c_char, c_int, c_long, c_void};

use capi::export;
use capi::memory::{bytes, text};
use net::Address;
use net::tcp::Read;
use net::wire::{Frame, LARGEST_FRAME};

use super::neighbours::route_to;
use super::stream::Stream;
use super::{datagrams, mac, names, settings, wait, with};
use crate::bindings::{net_settings_t, tcp_conn};
use crate::cards;

const LONGEST_DATAGRAM: c_int = 1400;
const SMALLEST_FRAME: usize = 14;
const RAW_KEPT_MS: u64 = 5000;
const PING_MS: u64 = 2000;
const MS_PER_TICK: u64 = 10;

pub fn ping(to: Address, sequence: u16) -> bool {
    const ID: u16 = 0x1234;
    let Some(route) = route_to(to) else { return false };
    with(|network, _| {
        network.echoes.retain(|&echo| echo != (to, sequence));
        network.wire.send(to, &Frame::echo(&route, ID, sequence));
    });
    wait(PING_MS, |network, _| network.echoes.iter().any(|&echo| echo == (to, sequence)).then_some(())).is_some()
}

fn ping_three_times(to: Address) -> Option<usize> {
    route_to(to)?;
    Some((1..=3).filter(|&sequence| ping(to, sequence)).count())
}

fn send_raw(frame: &[u8]) -> Option<()> {
    if !(SMALLEST_FRAME..=LARGEST_FRAME).contains(&frame.len()) {
        return None;
    }
    with(|network, now| network.raw_until = now + RAW_KEPT_MS);
    cards::send(frame)
}

fn receive_raw(out: &mut [u8], most_ms: u64) -> Option<usize> {
    let frame = wait(most_ms, |network, now| {
        network.raw_until = now + RAW_KEPT_MS;
        network.raw.pop_front()
    })?;
    let len = frame.len().min(out.len());
    out[..len].copy_from_slice(&frame[..len]);
    Some(len)
}

fn status(done: Option<()>) -> c_int {
    if done.is_some() { 0 } else { -1 }
}

export! {
    fn net_settings() -> net_settings_t {
        settings(|settings| net_settings_t {
            ip: settings.own.0,
            gateway: settings.gateway.0,
            dns: settings.name_server.0,
            mac: mac(),
            is_leased: settings.is_leased.into(),
        })
    }
    fn net_ping_gateway() -> c_int {
        ping_three_times(settings(|settings| settings.gateway)).map_or(-1, |count| count as c_int)
    }
    fn net_udp_readable(port: u16) -> c_int { datagrams::next_len(port).is_some().into() }
    fn net_udp_nread(port: u16) -> c_long { datagrams::next_len(port).unwrap_or(0) as c_long }
}

export! {
    unsafe fn net_ping_host(host: *const c_char) -> c_int {
        names::find(text(host)).and_then(ping_three_times).map_or(-1, |count| count as c_int)
    }
    unsafe fn dns_resolve(host: *const c_char, out: *mut u8) -> c_int {
        status(names::find(text(host)).map(|address| out.cast::<[u8; 4]>().write(address.0)))
    }
    unsafe fn parse_ipv4(address: *const c_char, out: *mut u8) -> c_int {
        status(Address::parse(text(address)).map(|address| out.cast::<[u8; 4]>().write(address.0)))
    }
    unsafe fn net_udp_send(to: *const u8, to_port: u16, port: u16, data: *const c_void, len: c_int) -> c_int {
        let to = Address(to.cast::<[u8; 4]>().read());
        let is_right = (0..=LONGEST_DATAGRAM).contains(&len);
        status(is_right.then(|| datagrams::send(to, to_port, port, bytes(data.cast(), len))).flatten())
    }
    unsafe fn net_udp_recv(
        port: u16, out: *mut c_void, max: c_int, from: *mut u8, from_port: *mut u16, most_ms: c_int,
    ) -> c_int {
        let Some(datagram) = datagrams::receive(port, most_ms.max(0) as u64) else { return -1 };
        let len = datagram.data.len().min(max.max(0) as usize);
        out.cast::<u8>().copy_from_nonoverlapping(datagram.data.as_ptr(), len);
        if let Some(from) = from.cast::<[u8; 4]>().as_mut() {
            *from = datagram.from.0;
        }
        if let Some(from_port) = from_port.as_mut() {
            *from_port = datagram.from_port;
        }
        len as c_int
    }
    unsafe fn net_raw_send(frame: *const c_void, len: c_int) -> c_int { status(send_raw(bytes(frame.cast(), len))) }
    unsafe fn net_raw_recv(out: *mut c_void, max: c_int, most_ms: c_int) -> c_int {
        let out = core::slice::from_raw_parts_mut(out.cast(), max.max(0) as usize);
        receive_raw(out, most_ms.max(0) as u64).map_or(-1, |len| len as c_int)
    }
}

export! {
    unsafe fn tcp_connect(connection: *mut tcp_conn, to: *const u8, port: u16) -> c_int {
        let stream = Stream::connect(Address(to.cast::<[u8; 4]>().read()), port).ok();
        connection.write(tcp_conn { id: stream.map_or(0, Stream::id), up: stream.is_some().into() });
        status(stream.map(|_| ()))
    }
    unsafe fn tcp_write(connection: *mut tcp_conn, data: *const u8, len: c_int) -> c_int {
        Stream::of((*connection).id).write(bytes(data.cast(), len)).map_or(-1, |()| len)
    }
    unsafe fn tcp_read(connection: *mut tcp_conn, out: *mut u8, max: c_int, ticks: u64) -> c_int {
        let out = core::slice::from_raw_parts_mut(out, max.max(0) as usize);
        match Stream::of((*connection).id).read(out, ticks * MS_PER_TICK) {
            Read::Data(len) => len as c_int,
            Read::Nothing => 0,
            Read::End => {
                (*connection).up = 0;
                -1
            }
        }
    }
    unsafe fn tcp_close(connection: *mut tcp_conn) {
        Stream::of((*connection).id).close();
        (*connection).up = 0;
    }
}
