use core::fmt::{self, Write};

use net::wire::{Arp, Frame, Route};
use net::{Address, Mac};

use super::{ShownMac, Wire, wait};
use crate::{cards, log};

const MOST: usize = 16;
const FRESH_MS: u64 = 60_000;
const USED_ANYWAY_MS: u64 = 15_000;
const ANSWER_MS: u64 = 2000;
const ASK_AGAIN_MS: u64 = 500;

#[derive(Clone, Copy)]
struct Neighbour {
    address: Address,
    mac: Option<Mac>,
    fresh_until: u64,
}

#[derive(Clone)]
pub struct Neighbours([Option<Neighbour>; MOST]);

impl Neighbours {
    pub const fn new() -> Self {
        Self([None; MOST])
    }

    fn find(&mut self, address: Address) -> Option<&mut Neighbour> {
        self.0.iter_mut().flatten().find(|neighbour| neighbour.address == address)
    }

    fn find_or_add(&mut self, address: Address) -> Option<&mut Neighbour> {
        if self.find(address).is_none() {
            let oldest = self.0.iter_mut().min_by_key(|place| place.map_or(0, |known| 1 + known.fresh_until))?;
            *oldest = Some(Neighbour { address, mac: None, fresh_until: 0 });
        }
        self.find(address)
    }

    /// Only what was asked for, known before, or is the gateway: any machine can claim any address.
    pub fn learn(&mut self, arp: &Arp, gateway: Address, now: u64) {
        let neighbour = if arp.from == gateway { self.find_or_add(gateway) } else { self.find(arp.from) };
        if let Some(neighbour) = neighbour {
            (neighbour.mac, neighbour.fresh_until) = (Some(arp.from_mac), now + FRESH_MS);
        }
    }

    pub fn print(&self, out: &mut impl Write, now: u64) -> fmt::Result {
        let known = self.0.iter().flatten().filter_map(|known| Some((known.address, known.mac?, known.fresh_until)));
        if known.clone().next().is_none() {
            writeln!(out, "  (empty)")?;
        }
        for (address, mac, fresh_until) in known {
            let state = if now < fresh_until { "fresh" } else { "stale" };
            writeln!(out, "  {address}  {}  {state}", ShownMac(mac))?;
        }
        Ok(())
    }
}

impl Wire {
    fn known_route(&mut self, to: Address, now: u64) -> Option<Route> {
        if let Some(route) = self.route_inside(to) {
            return Some(route);
        }
        let hop = self.next_hop(to);
        let mac = self.neighbours.find(hop).filter(|neighbour| now < neighbour.fresh_until)?.mac?;
        Some(self.route_with(to, mac))
    }

    fn old_route(&mut self, to: Address, now: u64) -> Option<Route> {
        let hop = self.next_hop(to);
        let neighbour = self.neighbours.find(hop)?;
        let mac = neighbour.mac?;
        neighbour.fresh_until = now + USED_ANYWAY_MS;
        log!("[net] {hop} did not answer, so its last known address {} is used", ShownMac(mac));
        Some(self.route_with(to, mac))
    }

    fn ask_for_neighbour(&mut self, to: Address) {
        let hop = self.next_hop(to);
        self.neighbours.find_or_add(hop);
        cards::send(Frame::ask_for(cards::address(), self.settings.own, hop).bytes());
    }
}

pub fn route_to(to: Address) -> Option<Route> {
    let mut asked_at = None;
    let route = wait(ANSWER_MS, |network, now| {
        let route = network.wire.known_route(to, now);
        if route.is_none() && !network.wire.settings.is_leased {
            return Some(None);
        }
        if route.is_none() && asked_at.is_none_or(|at| now - at >= ASK_AGAIN_MS) {
            asked_at = Some(now);
            network.wire.ask_for_neighbour(to);
        }
        route.map(Some)
    });
    route.flatten().or_else(|| super::with(|network, now| network.wire.old_route(to, now)))
}
