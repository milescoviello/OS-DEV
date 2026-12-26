use alloc::vec::Vec;

use crate::bytes::Bytes;
use crate::channels::Channel;
use crate::frames::{Elements, HEAD};
use crate::modes::{Mode, own_elements};
use crate::{Address, half};

const ANSWER_TO_JOINING: u8 = 0x10;
const LEAVES: u8 = 0xA0;
const PROVES_ITSELF: u8 = 0xB0;
const IS_THROWN_OUT: u8 = 0xC0;

/// What this side supports: WPA2 with a password, and AES for everything.
pub const OWN_SECURITY: [u8; 22] =
    [48, 20, 1, 0, 0x00, 0x0F, 0xAC, 4, 1, 0, 0x00, 0x0F, 0xAC, 4, 1, 0, 0x00, 0x0F, 0xAC, 2, 0, 0];

pub(crate) fn head(kind: u8, own: Address, other: Address) -> Bytes {
    Bytes::default().u8(kind).zeros(3).all(&other).all(&own).all(&other).zeros(2)
}

/// The password is not part of this step. It only is what is left of an older kind of security.
pub fn prove(own: Address, other: Address) -> Vec<u8> {
    const OPEN: u16 = 0;
    const FIRST: u16 = 1;
    head(PROVES_ITSELF, own, other).u16(OPEN).u16(FIRST).u16(0).0
}

pub struct Wish<'a> {
    pub name: &'a [u8],
    pub channel: Channel,
    pub is_open: bool,
    pub mode: Mode,
    pub own_streams: u8,
}

pub fn join(own: Address, other: Address, wish: &Wish) -> Vec<u8> {
    const IS_NETWORK: u16 = 1 << 0;
    const HAS_KEY: u16 = 1 << 4;
    const SHORT_SLOTS: u16 = 1 << 10;
    const LISTENS_EVERY: u16 = 10;
    const NAME: u8 = 0;
    const RATES: u8 = 1;
    const MORE_RATES: u8 = 50;
    const AT_2_GHZ: [u8; 8] = [0x82, 0x84, 0x8B, 0x96, 0x0C, 0x12, 0x18, 0x24];
    const MORE_AT_2_GHZ: [u8; 4] = [0x30, 0x48, 0x60, 0x6C];
    const AT_5_GHZ: [u8; 8] = [0x8C, 0x12, 0x98, 0x24, 0xB0, 0x48, 0x60, 0x6C];
    let &Wish { name, channel, is_open, ref mode, own_streams } = wish;
    let capabilities = IS_NETWORK | SHORT_SLOTS | if is_open { 0 } else { HAS_KEY };
    let start = head(0, own, other).u16(capabilities).u16(LISTENS_EVERY).u8(NAME).u8(name.len() as u8).all(name);
    let with_rates = if channel.is_2_ghz() {
        start.u8(RATES).u8(8).all(&AT_2_GHZ).u8(MORE_RATES).u8(4).all(&MORE_AT_2_GHZ)
    } else {
        start.u8(RATES).u8(8).all(&AT_5_GHZ)
    };
    let with_security = if is_open { with_rates } else { with_rates.all(&OWN_SECURITY) };
    with_security.all(&own_elements(mode, own_streams)).0
}

pub fn leave(own: Address, other: Address) -> Vec<u8> {
    const IS_LEAVING: u16 = 3;
    head(IS_THROWN_OUT, own, other).u16(IS_LEAVING).0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    MayJoin,
    HasJoined { number: u16 },
    Refused { why: u16 },
    ThrownOut { why: u16 },
}

pub fn read(frame: &[u8], own: Address, other: Address) -> Option<Step> {
    let is_for_us = frame.get(4..10)? == own && frame.get(10..16)? == other;
    let body = frame.get(HEAD..).filter(|_| is_for_us)?;
    let number = |at: usize| half(body.get(at..)?);
    match frame[0] {
        PROVES_ITSELF => Some(match number(4)? {
            0 => Step::MayJoin,
            why => Step::Refused { why },
        }),
        ANSWER_TO_JOINING => Some(match number(2)? {
            0 => Step::HasJoined { number: number(4)? & 0x3FFF },
            why => Step::Refused { why },
        }),
        LEAVES | IS_THROWN_OUT => Some(Step::ThrownOut { why: number(0)? }),
        _ => None,
    }
}

pub fn beacons_per_delivery(elements: &[u8]) -> u8 {
    const DELIVERY: u8 = 5;
    let delivery = Elements(elements).find(|(kind, _)| *kind == DELIVERY);
    delivery.and_then(|(_, data)| data.get(1).copied()).unwrap_or(1).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::{Announcement, Security, tests::beacon};
    use crate::modes::Width;

    const OWN: Address = [2, 0, 0, 0, 0, 1];
    const OTHER: Address = [2, 0, 0, 0, 0, 2];

    #[test]
    fn requests_have_their_addresses_and_elements() {
        let first = prove(OWN, OTHER);
        assert_eq!((first.len(), first[0]), (30, 0xB0));
        assert_eq!((&first[4..10], &first[10..16], &first[16..22]), (&OTHER[..], &OWN[..], &OTHER[..]));
        let channel = Channel { number: 36, is_quiet: false, widest: Width::Mhz80 };
        let wish = Wish { name: b"home", channel, is_open: false, mode: Mode::default(), own_streams: 2 };
        let second = join(OWN, OTHER, &wish);
        assert_eq!(second[24..34], [0x11, 4, 10, 0, 0, 4, b'h', b'o', b'm', b'e']);
        assert!(second.ends_with(&OWN_SECURITY));
        assert!(!join(OWN, OTHER, &Wish { is_open: true, ..wish }).ends_with(&OWN_SECURITY));
        let frame = beacon(OTHER, b"home", 0x11, &OWN_SECURITY);
        assert_eq!(Announcement::read(&frame).unwrap().security, Security::Wpa2);
    }

    #[test]
    fn answers_are_read_only_when_they_are_for_us() {
        let answer = |kind, body: &[u8]| {
            let mut frame = head(kind, OTHER, OWN).0;
            frame[10..16].copy_from_slice(&OTHER);
            [frame, body.to_vec()].concat()
        };
        let read_it = |frame: &[u8]| read(frame, OWN, OTHER);
        assert_eq!(read_it(&answer(0xB0, &[0, 0, 2, 0, 0, 0])), Some(Step::MayJoin));
        assert_eq!(read_it(&answer(0xB0, &[0, 0, 2, 0, 17, 0])), Some(Step::Refused { why: 17 }));
        assert_eq!(read_it(&answer(0x10, &[1, 0, 0, 0, 5, 0xC0])), Some(Step::HasJoined { number: 5 }));
        assert_eq!(read_it(&answer(0xC0, &[15, 0])), Some(Step::ThrownOut { why: 15 }));
        assert_eq!(read_it(&answer(0xB0, &[0, 0, 2])), None);
        assert_eq!(read(&answer(0xC0, &[15, 0]), OTHER, OWN), None);
    }

    #[test]
    fn the_delivery_element_has_its_period() {
        assert_eq!(beacons_per_delivery(&[1, 1, 2, 5, 4, 0, 3, 0, 0]), 3);
        assert_eq!((beacons_per_delivery(&[5, 4, 0, 0, 0, 0]), beacons_per_delivery(&[])), (1, 1));
    }
}
