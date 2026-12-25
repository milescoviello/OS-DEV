use capi::export;
use net::Address;
use net::wire::{Frame, LARGEST_FRAME};

use super::neighbours::route_to;
use super::{mac, settings, wait, with};
use crate::bindings::net_settings_t;
use crate::cards;

pub const LONGEST_DATAGRAM: usize = 1400;
const SMALLEST_FRAME: usize = 14;
const RAW_KEPT_MS: u64 = 5000;
const PING_MS: u64 = 2000;

pub fn ping(to: Address, sequence: u16) -> bool {
    const ID: u16 = 0x1234;
    let Some(route) = route_to(to) else { return false };
    with(|network, _| {
        network.echoes.retain(|&echo| echo != (to, sequence));
        network.wire.send(to, &Frame::echo(&route, ID, sequence));
    });
    wait(PING_MS, |network, _| network.echoes.iter().any(|&echo| echo == (to, sequence)).then_some(())).is_some()
}

pub fn ping_three_times(to: Address) -> Option<usize> {
    route_to(to)?;
    Some((1..=3).filter(|&sequence| ping(to, sequence)).count())
}

pub fn ping_gateway() -> Option<usize> {
    ping_three_times(settings(|settings| settings.gateway))
}

pub fn fetch_from_gateway(name: &[u8], out: &mut [u8]) -> Option<usize> {
    super::transfer::fetch_file(settings(|settings| settings.gateway), name, out)
}

pub fn send_raw(frame: &[u8]) -> Option<()> {
    if !(SMALLEST_FRAME..=LARGEST_FRAME).contains(&frame.len()) {
        return None;
    }
    with(|network, now| network.raw_until = now + RAW_KEPT_MS);
    cards::send(frame)
}

pub fn receive_raw(out: &mut [u8], most_ms: u64) -> Option<usize> {
    let frame = wait(most_ms, |network, now| {
        network.raw_until = now + RAW_KEPT_MS;
        network.raw.pop_front()
    })?;
    let len = frame.len().min(out.len());
    out[..len].copy_from_slice(&frame[..len]);
    Some(len)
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
}
