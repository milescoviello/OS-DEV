use core::fmt::{self, Write};

use net::Address;
use net::dns::{Answer, LARGEST_QUERY, read_answer, write_query};

use super::{datagrams, random_number, settings};
use crate::lock::Lock;
use crate::timer;

const PORT: u16 = 53;
const TRIES: u32 = 5;
const EACH_MS: u64 = 1000;
const FRESH_MS: u64 = 60_000;
const LONGEST_KEPT: usize = 63;

#[derive(Clone, Copy)]
struct Known {
    name: [u8; LONGEST_KEPT],
    len: usize,
    address: Address,
    fresh_until: u64,
}

static KNOWN: Lock<[Option<Known>; 8]> = Lock::new([None; 8]);

impl Known {
    fn name(&self) -> &[u8] {
        &self.name[..self.len]
    }
}

fn find_known(name: &[u8]) -> Option<Address> {
    let known = KNOWN.lock();
    let known = known.iter().flatten().find(|known| known.name() == name)?;
    (timer::ms() < known.fresh_until).then_some(known.address)
}

fn keep(host: &[u8], address: Address) {
    if host.len() > LONGEST_KEPT {
        return;
    }
    let mut name = [0; LONGEST_KEPT];
    name[..host.len()].copy_from_slice(host);
    let mut all = KNOWN.lock();
    let same = all.iter().position(|known| known.is_some_and(|known| known.name() == host));
    let age = |place: &usize| all[*place].map_or(0, |known| known.fresh_until);
    if let Some(place) = same.or_else(|| (0..all.len()).min_by_key(age)) {
        all[place] = Some(Known { name, len: host.len(), address, fresh_until: timer::ms() + FRESH_MS });
    }
}

pub fn find(host: &[u8]) -> Option<Address> {
    if let Some(address) = Address::parse(host).or_else(|| find_known(host)) {
        return Some(address);
    }
    let id = random_number() as u16;
    let mut query = [0; LARGEST_QUERY];
    let len = write_query(&mut query, id, host)?;
    let server = settings(|settings| settings.name_server);
    let address =
        datagrams::ask(server, PORT, &query[..len], TRIES, EACH_MS, |message| match read_answer(message, id) {
            Answer::Address(address) => Some(Some(address)),
            Answer::NoAddress => Some(None),
            Answer::OfAnotherQuery => None,
        })??;
    keep(host, address);
    Some(address)
}

pub fn print(out: &mut impl Write, now: u64) -> fmt::Result {
    let all = *KNOWN.lock();
    if all.iter().all(Option::is_none) {
        writeln!(out, "  (empty)")?;
    }
    for known in all.iter().flatten() {
        let state = if now < known.fresh_until { "fresh" } else { "stale" };
        writeln!(out, "  {} -> {}  {state}", known.name().escape_ascii(), known.address)?;
    }
    Ok(())
}
