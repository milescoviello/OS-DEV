use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::tree::{Item, Kind, items};
use super::window::Window;
use crate::cards;

const CARD: &str = "eth0";
const LOOP: &str = "lo";
const FILES: [&str; 12] = [
    "addr_assign_type",
    "address",
    "carrier",
    "dev_id",
    "flags",
    "ifindex",
    "iflink",
    "mtu",
    "operstate",
    "speed",
    "tx_queue_len",
    "type",
];
const COUNTS: [&str; 6] = ["rx_bytes", "rx_errors", "rx_packets", "tx_bytes", "tx_errors", "tx_packets"];

pub fn inside(directory: &[&str]) -> Option<Vec<Item>> {
    Some(match directory {
        [] => items(&Kind::Directory, [LOOP].into_iter().chain(cards::is_there().then_some(CARD))),
        [LOOP | CARD] => {
            let mut inside = items(&Kind::File, FILES);
            inside.extend(items(&Kind::Directory, ["statistics"]));
            inside.push(Item { name: "subsystem".into(), kind: Kind::Link("../../net".into()) });
            inside
        }
        [LOOP | CARD, "statistics"] => items(&Kind::File, COUNTS),
        _ => return None,
    })
}

pub fn print(out: &mut Window, parts: &[&str]) -> fmt::Result {
    let is_loop = parts.first() == Some(&LOOP);
    let ([received, frames], [sent, frames_sent]) = if is_loop { ([0; 2], [0; 2]) } else { cards::traffic() };
    let is_up = is_loop || cards::is_there();
    match parts[1..] {
        ["address"] => {
            let address = if is_loop { [0; 6] } else { cards::address() };
            let [a, b, c, d, e, f] = address;
            writeln!(out, "{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}")
        }
        ["carrier"] => writeln!(out, "{}", u8::from(is_up)),
        ["operstate"] => writeln!(
            out,
            "{}",
            if is_loop {
                "unknown"
            } else if is_up {
                "up"
            } else {
                "down"
            }
        ),
        ["mtu"] => writeln!(out, "{}", if is_loop { 65536 } else { 1500 }),
        ["ifindex" | "iflink"] => writeln!(out, "{}", if is_loop { 1 } else { 2 }),
        ["type"] => writeln!(out, "{}", if is_loop { 772 } else { 1 }),
        ["flags"] => writeln!(out, "{}", if is_loop { "0x9" } else { "0x1003" }),
        ["speed"] if is_loop => Err(fmt::Error),
        ["speed" | "tx_queue_len"] => writeln!(out, "1000"),
        ["addr_assign_type"] => writeln!(out, "0"),
        ["dev_id"] => writeln!(out, "0x0"),
        ["statistics", "rx_bytes"] => writeln!(out, "{received}"),
        ["statistics", "rx_packets"] => writeln!(out, "{frames}"),
        ["statistics", "tx_bytes"] => writeln!(out, "{sent}"),
        ["statistics", "tx_packets"] => writeln!(out, "{frames_sent}"),
        ["statistics", _] => writeln!(out, "0"),
        _ => Err(fmt::Error),
    }
}
