use alloc::vec::Vec;

use crate::Address;
use crate::frames::{Announcement, Security};

const MOST: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub name: Vec<u8>,
    pub address: Address,
    pub channel: u8,
    pub signal: i8,
    pub security: Security,
    pub beacon_interval: u16,
    pub elements: Vec<u8>,
}

#[derive(Default)]
pub struct Networks(Vec<Network>);

fn copy(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len()).ok()?;
    copy.extend_from_slice(bytes);
    Some(copy)
}

impl Networks {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// A strong sender is also heard on the channels beside its own, so what it says about itself counts more.
    pub fn add(&mut self, seen: &Announcement, heard_on: u8, signal: i8) -> Option<()> {
        let network = Network {
            name: copy(seen.name)?,
            address: seen.address,
            channel: seen.channel.unwrap_or(heard_on),
            signal,
            security: seen.security,
            beacon_interval: seen.beacon_interval,
            elements: copy(seen.elements)?,
        };
        if let Some(known) = self.0.iter_mut().find(|known| known.address == seen.address) {
            let is_hidden = seen.name.iter().all(|&byte| byte == 0) && !known.name.is_empty();
            if is_hidden {
                known.signal = known.signal.max(signal);
            } else {
                *known = Network { signal: known.signal.max(signal), ..network };
            }
        } else if self.0.len() < MOST {
            self.0.try_reserve(1).ok()?;
            self.0.push(network);
        }
        Some(())
    }

    pub fn strongest_first(&mut self) -> &[Network] {
        self.0.sort_by_key(|network| core::cmp::Reverse(network.signal));
        &self.0
    }

    /// One name can stand for several senders with different kinds of security. Above channel 14 there is more room, so
    /// a sender there is faster unless it is far away.
    pub fn best_named(&self, name: &[u8]) -> Option<&Network> {
        const LAST_OF_2_GHZ: u8 = 14;
        const FAR: i8 = -70;
        let named = self.0.iter().filter(|network| network.name == name);
        named.max_by_key(|network| {
            let is_fast = network.channel > LAST_OF_2_GHZ && network.signal > FAR;
            (network.security != Security::Other, is_fast, network.signal)
        })
    }
}

pub fn best_signal_dbm(strengths: u32) -> i8 {
    let strongest = strengths.to_le_bytes().into_iter().take(3).filter(|&below_zero| below_zero != 0).min();
    strongest.map_or(i8::MIN, |below_zero| (-i16::from(below_zero)).max(i8::MIN.into()) as i8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::tests::beacon;

    #[test]
    fn a_network_is_listed_once_with_its_best_signal() {
        let mut networks = Networks::new();
        let mut hear = |address, name: &[u8], channel, signal| {
            let frame = beacon([address; 6], name, 1, &[]);
            networks.add(&Announcement::read(&frame).unwrap(), channel, signal).unwrap();
        };
        hear(1, b"home", 6, -70);
        hear(1, b"home", 6, -50);
        hear(1, b"", 6, -60);
        hear(2, b"home", 36, -40);
        hear(3, b"cafe", 11, -90);
        let all: Vec<_> =
            networks.strongest_first().iter().map(|network| (network.address[0], network.signal)).collect();
        assert_eq!(all, [(2, -40), (1, -50), (3, -90)]);
        assert_eq!(networks.best_named(b"home").map(|network| network.channel), Some(36));
        assert_eq!(networks.best_named(b"other"), None);
        let frame = beacon([4; 6], b"home", 0x11, &[]);
        networks.add(&Announcement::read(&frame).unwrap(), 1, -10).unwrap();
        assert_eq!(networks.best_named(b"home").map(|network| network.channel), Some(36), "not the unknown kind");
    }

    #[test]
    fn the_best_antenna_counts() {
        assert_eq!(best_signal_dbm(0x0000_2D37), -45);
        assert_eq!(best_signal_dbm(0x0000_0037), -55);
        assert_eq!((best_signal_dbm(0), best_signal_dbm(0xC8)), (i8::MIN, i8::MIN));
    }
}
