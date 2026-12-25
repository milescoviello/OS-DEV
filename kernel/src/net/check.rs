use capi::export;
use tls::Peer;
use tls::certificate::HostMatch;

use super::neighbours::route_to;
use super::programs::ping;
use super::{ShownMac, http, mac, names, secure, settings, zeroed};
use crate::{cards, log};

const SITE: &[u8] = b"example.com";
const PAGE: usize = 4096;

fn first_line(page: &[u8]) -> impl core::fmt::Display {
    page.split(|byte| matches!(byte, b'\r' | b'\n')).next().unwrap_or_default().escape_ascii()
}

fn check_http(page: &mut [u8]) {
    if let Some(len) = http::get(SITE, b"/", page).filter(|&len| len > 0) {
        return log!("[net] HTTP GET example.com -> {len} bytes, status: {}\n", first_line(&page[..len]));
    }
    match names::find(SITE) {
        Some(address) => log!(
            "[net] HTTP GET example.com failed: the name resolved to {address} but the HTTP exchange did not complete\n"
        ),
        None => {
            let (gateway, server) = settings(|settings| (settings.gateway, settings.name_server));
            log!("[net] HTTP GET example.com failed: the NAME did not resolve (dns {server}, gw {gateway})\n");
        }
    }
}

fn check_https(page: &mut [u8]) {
    let mut peer = Peer::default();
    let Some(len) = secure::get(SITE, b"/", page, &mut peer).filter(|&len| len > 0) else {
        return log!("[tls] HTTPS GET example.com failed (no internet route, blocked :443, or handshake error)\n");
    };
    log!("[tls] HTTPS GET example.com -> {len} bytes, status: {}", first_line(&page[..len]));
    log!(
        "[tls] cert CN={} expires {} | chain={} host={} certverify={}\n",
        peer.common_name.bytes().escape_ascii(),
        peer.not_after.bytes().escape_ascii(),
        if peer.anchored { "trusted-root" } else { "UNVERIFIED" },
        match peer.host {
            Some(HostMatch::Yes) => "match",
            Some(HostMatch::No) => "MISMATCH",
            _ => "n/a",
        },
        if matches!(peer.signature, Some(Ok(()))) { "ok" } else { "FAIL" }
    );
}

fn check() {
    if !cards::is_there() {
        return log!("[net] no supported NIC found (tried e1000, rtl8139).\n");
    }
    let (own, gateway, is_leased) = settings(|settings| (settings.own, settings.gateway, settings.is_leased));
    let source = if is_leased { "DHCP" } else { "no lease -- SLIRP default" };
    log!("[net] {} up. our MAC = {}, IP = {own} ({source})", cards::name(), ShownMac(mac()));
    let Some(route) = route_to(gateway) else { return log!("[net] ARP for {gateway} timed out.\n") };
    log!("[net] ARP: {gateway} is at {}", ShownMac(route.mac));
    let answers = (1..=3).filter(|&sequence| {
        let is_answered = ping(gateway, sequence);
        if is_answered {
            log!("[net] ping {gateway}: reply seq={sequence}");
        } else {
            log!("[net] ping {gateway}: seq={sequence} timed out");
        }
        is_answered
    });
    log!("[net] {}/3 echo replies. Networking works!", answers.count());
    if let Some(mut page) = zeroed(PAGE) {
        check_http(&mut page);
        check_https(&mut page);
    }
}

export! {
    fn net_demo() {
        check();
        log!("[net] boot network self-test finished");
    }
}
