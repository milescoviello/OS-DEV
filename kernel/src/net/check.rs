use core::ffi::{CStr, c_char, c_int};

use capi::export;

use super::neighbours::route_to;
use super::programs::ping;
use super::{ShownMac, http, mac, names, settings, zeroed};
use crate::bindings::{tls_cert_status, tls_chain_anchored, tls_get, tls_host_match, tls_leaf_cn, tls_leaf_expiry};
use crate::{cards, log};

const SITE: &CStr = c"example.com";
const PAGE: usize = 4096;

fn first_line(page: &[u8]) -> impl core::fmt::Display {
    page.split(|byte| matches!(byte, b'\r' | b'\n')).next().unwrap_or_default().escape_ascii()
}

fn check_http(page: &mut [u8]) {
    let site = SITE.to_bytes();
    if let Some(len) = http::get(site, b"/", page).filter(|&len| len > 0) {
        return log!("[net] HTTP GET example.com -> {len} bytes, status: {}\n", first_line(&page[..len]));
    }
    match names::find(site) {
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
    // SAFETY: both names are C strings, and the page is as long as the size passed with it.
    let len = unsafe { tls_get(SITE.as_ptr(), c"/".as_ptr(), page.as_mut_ptr(), page.len() as c_int) };
    let Some(page) = usize::try_from(len).ok().filter(|&len| len > 0).map(|len| &page[..len]) else {
        return log!("[tls] HTTPS GET example.com failed (no internet route, blocked :443, or handshake error)\n");
    };
    // SAFETY: these return C strings that are never freed.
    let shown = |text: *const c_char| unsafe { CStr::from_ptr(text) }.to_bytes().escape_ascii();
    // SAFETY: these only read what the last connection left.
    let (name, expiry, is_known, host, signature) =
        unsafe { (tls_leaf_cn(), tls_leaf_expiry(), tls_chain_anchored() != 0, tls_host_match(), tls_cert_status()) };
    log!("[tls] HTTPS GET example.com -> {len} bytes, status: {}", first_line(page));
    log!(
        "[tls] cert CN={} expires {} | chain={} host={} certverify={}\n",
        shown(name),
        shown(expiry),
        if is_known { "trusted-root" } else { "UNVERIFIED" },
        match host {
            1 => "match",
            0 => "MISMATCH",
            _ => "n/a",
        },
        if signature == 0 { "ok" } else { "FAIL" }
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
