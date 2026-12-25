use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use shell::quote::unmarked;
use ulib::files;
use ulib::system::{Name, address_text, fetch_by_tftp, network_text, ping_gateway, ping_host, request_address};

use super::super::words::Words;
use super::Takes::*;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("ifconfig", Nothing, addresses),
    ("netinfo", Nothing, addresses),
    ("dhcp", Nothing, lease),
    ("tftp", Something, tftp),
    ("fw", Anything, firewall),
    ("ping", Anything, ping),
    ("resolve", Something, resolve),
];

pub fn text(room: &mut [u8], read: impl FnOnce(&mut [u8]) -> Option<u64>) -> Option<&[u8]> {
    let len = usize::try_from(read(room)?).ok()?;
    room.get(..len)
}

fn addresses(shell: &mut Shell, _: &[u8]) {
    let mut room = [0; 127];
    match text(&mut room, network_text) {
        Some(text) if !text.is_empty() => say!(shell, text),
        _ => say!(shell, "ifconfig: unavailable\n"),
    }
}

fn lease(shell: &mut Shell, rest: &[u8]) {
    say!(shell, "dhcp: requesting a lease (DISCOVER -> OFFER -> REQUEST -> ACK)...\n");
    if request_address().is_none() {
        say!(shell, "dhcp: no response from a DHCP server\n");
        shell.status = 1;
        return;
    }
    say!(shell, "dhcp: lease acquired. new configuration:\n");
    addresses(shell, rest);
}

fn tftp(shell: &mut Shell, rest: &[u8]) {
    const LARGEST: usize = (1 << 20) - 1;
    let mut words = Words(rest);
    if !words.take(b"get ") {
        return shell.run_unknown(&[b"tftp ", rest].concat(), b"tftp");
    }
    let (remote, local) = (words.next().unwrap_or_default(), words.next());
    let mut room = vec![0; LARGEST];
    let content = text(&mut room, |room| fetch_by_tftp(Name(&remote), room));
    let Some(content) = content else {
        say!(shell, "tftp: transfer failed (no server / not found / too big)\n");
        shell.status = 1;
        return;
    };
    match local {
        None => say!(shell, content),
        Some(name) if files::write(&name, content) => {
            say!(shell, format!("tftp: saved {} bytes to ", content.len()), name, "\n");
        }
        Some(name) => {
            say!(shell, "tftp: cannot write ", name, "\n");
            shell.status = 1;
        }
    }
}

fn firewall(shell: &mut Shell, rest: &[u8]) {
    const RULES: &[u8] = b"/proc/fw";
    let rule = Words(rest).rest();
    if !rule.is_empty() && !files::write(RULES, rule) {
        return say!(shell, "fw: bad rule (try: fw drop in icmp | fw allow out tcp 80 | fw flush)\n");
    }
    match shell.read(RULES) {
        Some(text) => say!(shell, text),
        None if rule.is_empty() => say!(shell, "fw: unavailable\n"),
        None => {}
    }
}

fn address(host: &[u8]) -> Option<Vec<u8>> {
    let mut room = [0; 40];
    address_text(Name(host), &mut room)?;
    room.split(|&byte| byte == 0).next().map(<[u8]>::to_vec)
}

fn ping(shell: &mut Shell, rest: &[u8]) {
    let Some(host) = Words(rest).next() else {
        return match ping_gateway() {
            Some(count) => say!(shell, format!("gateway: {count}/3 replies\n")),
            None => say!(shell, "ping: no network\n"),
        };
    };
    let Some(address) = address(&host) else {
        shell.error("ping: cannot resolve ");
        return say!(shell, host, "\n");
    };
    let address = address.split(|&byte| byte == b'\n').next().unwrap_or_default();
    say!(shell, "PING ", host, " (", address, ") ...\n");
    match ping_host(Name(&host)) {
        Some(count) => say!(shell, format!("{count}/3 echo replies\n")),
        None => say!(shell, "ping: no route to host\n"),
    }
}

fn resolve(shell: &mut Shell, rest: &[u8]) {
    let host = unmarked(rest);
    match address(&host) {
        Some(address) => say!(shell, host, " -> ", address),
        None => shell.error("resolve: failed\n"),
    }
}
