use alloc::collections::VecDeque;
use alloc::vec::Vec;

use super::{Place, push_newest, takes_in};

const MOST_REFUSALS: usize = 64;
const KEPT_MS: u64 = 5000;

struct Port {
    place: Place,
    until: Option<u64>,
}

struct Refusal {
    own_port: u16,
    by: Place,
    at: u64,
}

/// The programs of this system use a port without a socket. Whatever they sent from is theirs for a while.
pub struct Ports {
    used: Vec<Port>,
    refusals: VecDeque<Refusal>,
    second: u64,
    refused_in_second: u32,
}

impl Ports {
    pub const fn new() -> Self {
        Self { used: Vec::new(), refusals: VecDeque::new(), second: 0, refused_in_second: 0 }
    }

    fn add(&mut self, port: Port) -> Option<()> {
        self.used.try_reserve(1).ok()?;
        self.used.push(port);
        Some(())
    }

    pub fn take(&mut self, place: Place) -> Option<()> {
        self.add(Port { place, until: None })
    }

    pub fn give_back(&mut self, place: Place) {
        if let Some(at) = self.used.iter().position(|port| port.place == place && port.until.is_none()) {
            self.used.swap_remove(at);
        }
        self.refusals.retain(|refusal| refusal.own_port != place.1);
    }

    pub fn use_for_a_while(&mut self, own_port: u16, now: u64) {
        self.used.retain(|port| port.until.is_none_or(|until| now < until));
        match self.used.iter_mut().find(|port| port.place.1 == own_port) {
            Some(Port { until: None, .. }) => {}
            Some(Port { until, .. }) => *until = Some(now + KEPT_MS),
            None => _ = self.add(Port { place: (net::Address::ANY_OF_BOTH, own_port), until: Some(now + KEPT_MS) }),
        }
    }

    pub fn has(&self, place: Place, now: u64) -> bool {
        let is_used = |port: &Port| port.until.is_none_or(|until| now < until) && takes_in(port.place, place);
        place.1 == net::dhcp::CLIENT_PORT || self.used.iter().any(is_used)
    }

    /// As many as Linux sends. A flood of messages must not make this machine send another one.
    pub fn may_refuse(&mut self, now: u64) -> bool {
        const MOST_PER_SECOND: u32 = 1000;
        if now / 1000 != self.second {
            (self.second, self.refused_in_second) = (now / 1000, 0);
        }
        self.refused_in_second += 1;
        self.refused_in_second <= MOST_PER_SECOND
    }

    pub fn note_refusal(&mut self, own_port: u16, by: Place, now: u64) {
        push_newest(&mut self.refusals, MOST_REFUSALS, Refusal { own_port, by, at: now });
    }

    fn place_of_refusal(&self, own_port: u16, by: Place, now: u64) -> Option<usize> {
        let is_it = |refusal: &Refusal| (refusal.own_port, refusal.by) == (own_port, by) && now - refusal.at < KEPT_MS;
        self.refusals.iter().position(is_it)
    }

    pub fn was_refused(&self, own_port: u16, by: Place, now: u64) -> bool {
        self.place_of_refusal(own_port, by, now).is_some()
    }

    pub fn take_refusal(&mut self, own_port: u16, by: Place, now: u64) -> bool {
        let found = self.place_of_refusal(own_port, by, now);
        self.refusals.retain(|refusal| (refusal.own_port, refusal.by) != (own_port, by));
        found.is_some()
    }
}
