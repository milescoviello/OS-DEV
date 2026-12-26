use net::clock::{MESSAGE, PORT, read_answer, write_query};

use super::{datagrams, names, random_number};
use crate::log;
use crate::timer::clock_chip;

const SERVERS: [&[u8]; 2] = [b"time.cloudflare.com", b"pool.ntp.org"];

fn ask() -> Option<u32> {
    const TRIES: u32 = 2;
    const EACH_MS: u64 = 1000;
    SERVERS.iter().find_map(|name| {
        let stamp = u64::from(random_number()) << 32 | u64::from(random_number());
        let query: [u8; MESSAGE] = write_query(stamp);
        datagrams::ask(names::find(name)?, PORT, &query, TRIES, EACH_MS, |message| read_answer(message, stamp))
    })
}

/// The clock of a machine whose battery is empty starts years ago, and then no certificate is valid.
pub fn set() {
    const CLOSE_ENOUGH: u32 = 2;
    let Some(now) = ask() else { return log!("[clock] no time server answers") };
    let before = clock_chip::seconds();
    if now.abs_diff(before) > CLOSE_ENOUGH {
        clock_chip::set(now);
        log!("[clock] set by the network, {} s off before", now.abs_diff(before));
    }
}
