use alloc::vec::Vec;

use crate::frames::HEAD;
use crate::{Address, half};

const ETHERNET: usize = 14;
const TO_NETWORK: u8 = 1 << 0;
const FROM_NETWORK: u8 = 1 << 1;
const HAS_MORE_PARTS: u8 = 1 << 2;
const IS_ENCRYPTED: u8 = 1 << 6;
const DATA: u8 = 0x08;
const HAS_PRIORITY: u8 = 1 << 7;
const COUNTER: usize = 8;
const HAS_LONG_COUNTER: u8 = 1 << 5;
const ENVELOPE: [u8; 6] = [0xAA, 0xAA, 0x03, 0, 0, 0];

pub const KEY_MESSAGE: u16 = 0x888E;

pub fn kind(ethernet: &[u8]) -> Option<u16> {
    ethernet.get(12..)?.first_chunk().map(|kind| u16::from_be_bytes(*kind))
}

#[derive(Clone, Copy, Default)]
pub struct Numbers {
    pub counter: Option<u64>,
    pub with_priority: Option<u16>,
}

/// The card encrypts what comes behind the counter, and adds a code to the end.
pub fn from_ethernet(ethernet: &[u8], own: Address, other: Address, numbers: Numbers) -> Option<[Vec<u8>; 2]> {
    let Numbers { counter, with_priority } = numbers;
    let (head, payload) = ethernet.split_at_checked(ETHERNET)?;
    let mut frame = Vec::new();
    let mut body = Vec::new();
    body.try_reserve_exact(COUNTER + ENVELOPE.len() + 2 + payload.len()).ok()?;
    let kind = DATA | if with_priority.is_some() { HAS_PRIORITY } else { 0 };
    frame.extend([kind, TO_NETWORK | if counter.is_some() { IS_ENCRYPTED } else { 0 }, 0, 0]);
    frame.extend(other);
    frame.extend(own);
    frame.extend_from_slice(&head[..6]);
    frame.extend((with_priority.unwrap_or(0) << 4).to_le_bytes());
    if with_priority.is_some() {
        frame.extend([0, 0]);
    }
    if let Some(counter) = counter {
        let [a, b, c, d, e, f, ..] = counter.to_le_bytes();
        body.extend([a, b, 0, HAS_LONG_COUNTER, c, d, e, f]);
    }
    body.extend(ENVELOPE);
    body.extend_from_slice(&head[12..]);
    body.extend_from_slice(payload);
    Some([frame, body])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Encrypted {
    pub key: u8,
    pub counter: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Data {
    pub packets: Vec<Vec<u8>>,
    pub is_to_all: bool,
    pub encrypted: Option<Encrypted>,
    pub is_repeated: bool,
    pub number: u16,
    pub traffic: Option<u8>,
}

fn packet(to: &[u8], from: &[u8], content: &[u8]) -> Option<Vec<u8>> {
    let payload = content.strip_prefix(&ENVELOPE)?;
    let mut packet = Vec::new();
    packet.try_reserve_exact(12 + payload.len()).ok()?;
    packet.extend_from_slice(to);
    packet.extend_from_slice(from);
    packet.extend_from_slice(payload);
    Some(packet)
}

/// The bit that says that a frame holds several packets is not protected. Whoever sets it on another frame makes the
/// start of its content look like an address, so a frame with that address is thrown away (CVE-2020-24588).
fn packets(mut content: &[u8]) -> Option<Vec<Vec<u8>>> {
    const HEAD_OF_PART: usize = 14;
    let mut packets = Vec::new();
    while let Some((head, rest)) = content.split_at_checked(HEAD_OF_PART) {
        let len = usize::from(u16::from_be_bytes([head[12], head[13]]));
        if head[..6] == ENVELOPE {
            return None;
        }
        packets.try_reserve(1).ok()?;
        packets.push(packet(&head[..6], &head[6..12], rest.get(..len)?)?);
        content = rest.get(len.next_multiple_of(4)..).unwrap_or_default();
    }
    Some(packets)
}

impl Data {
    pub fn read(frame: &[u8], other: Address) -> Option<Self> {
        const KIND: u8 = 0b1100;
        const IS_EMPTY: u8 = 1 << 6;
        const IS_REPEATED: u8 = 1 << 3;
        const TO_ALL: u8 = 1 << 0;
        const HAS_SEVERAL: u8 = 1 << 7;
        let &[kind, flags, ..] = frame else { return None };
        let is_from_network = flags & (TO_NETWORK | FROM_NETWORK) == FROM_NETWORK && frame.get(10..16)? == other;
        if kind & KIND != DATA || kind & IS_EMPTY != 0 || !is_from_network || flags & HAS_MORE_PARTS != 0 {
            return None;
        }
        let number = half(frame.get(22..)?)?;
        if number & 0xF != 0 {
            return None;
        }
        let (traffic, mut body) = match frame.get(HEAD..)? {
            [how, _, body @ ..] if kind & HAS_PRIORITY != 0 => (Some(*how), body),
            _ if kind & HAS_PRIORITY != 0 => return None,
            body => (None, body),
        };
        let mut encrypted = None;
        if flags & IS_ENCRYPTED != 0 {
            let (&[a, b, _, key, c, d, e, f], rest) = body.split_first_chunk::<COUNTER>()?;
            if key & HAS_LONG_COUNTER == 0 {
                return None;
            }
            encrypted = Some(Encrypted { key: key >> 6, counter: u64::from_le_bytes([a, b, c, d, e, f, 0, 0]) });
            body = rest;
        }
        let packets = if traffic.is_some_and(|how| how & HAS_SEVERAL != 0) {
            packets(body)?
        } else {
            [packet(&frame[4..10], &frame[16..22], body)?].into()
        };
        let is_to_all = frame[4] & TO_ALL != 0;
        let (is_repeated, number, traffic) = (flags & IS_REPEATED != 0, number >> 4, traffic.map(|how| how & 0xF));
        Some(Self { packets, is_to_all, encrypted, is_repeated, number, traffic })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: Address = [2, 0, 0, 0, 0, 1];
    const OTHER: Address = [2, 0, 0, 0, 0, 2];
    const FAR: Address = [2, 0, 0, 0, 0, 3];

    fn ethernet(to: Address, from: Address) -> Vec<u8> {
        [&to[..], &from, &[8, 0], b"payload"].concat()
    }

    fn received(encrypted: bool, more_head: &[u8]) -> Vec<u8> {
        let flags = FROM_NETWORK | if encrypted { IS_ENCRYPTED } else { 0 };
        let counter: &[u8] = if encrypted { &[4, 3, 0, 0x60, 2, 1, 0, 0] } else { &[] };
        let kind = if more_head.is_empty() { DATA } else { DATA | 0x80 };
        [&[kind, flags, 0, 0][..], &OWN, &OTHER, &FAR, &[0x20, 1], more_head, counter, &ENVELOPE, &[8, 0], b"payload"]
            .concat()
    }

    #[test]
    fn a_packet_gets_the_addresses_of_the_air() {
        let counted = Numbers { counter: Some(0x0102_0304), with_priority: None };
        let [frame, body] = from_ethernet(&ethernet(FAR, OWN), OWN, OTHER, counted).unwrap();
        assert_eq!((frame.len(), &frame[..2]), (HEAD, &[8, 0x41][..]));
        assert_eq!((&frame[4..10], &frame[10..16], &frame[16..22]), (&OTHER[..], &OWN[..], &FAR[..]));
        assert_eq!(body[..COUNTER], [4, 3, 0, 0x20, 2, 1, 0, 0]);
        assert_eq!(body[COUNTER..], [&ENVELOPE[..], &[8, 0], b"payload"].concat());
        let numbered = Numbers { counter: None, with_priority: Some(0x123) };
        let [frame, body] = from_ethernet(&ethernet(FAR, OWN), OWN, OTHER, numbered).unwrap();
        assert_eq!((frame[0], &frame[22..], body.len()), (0x88, &[0x30, 0x12, 0, 0][..], 15));
        assert!(from_ethernet(&[0; 13], OWN, OTHER, Numbers::default()).is_none());
    }

    #[test]
    fn a_frame_becomes_a_packet() {
        for more_head in [&[][..], &[5, 0]] {
            let data = Data::read(&received(true, more_head), OTHER).unwrap();
            assert_eq!((data.packets, data.is_to_all, data.number), (std::vec![ethernet(OWN, FAR)], false, 0x12));
            assert_eq!(data.traffic, more_head.first().copied());
            assert_eq!(data.encrypted, Some(Encrypted { key: 1, counter: 0x0102_0304 }));
            assert_eq!(Data::read(&received(false, more_head), OTHER).unwrap().encrypted, None);
        }
        assert_eq!(kind(&ethernet(OWN, FAR)), Some(0x800));
    }

    #[test]
    fn a_frame_can_hold_several_packets() {
        let part = |payload: &[u8]| {
            let content = [&ENVELOPE[..], &[8, 0], payload].concat();
            let len = (content.len() as u16).to_be_bytes();
            [&OWN[..], &FAR, &len, &content, &[0; 3][..content.len().next_multiple_of(4) - content.len()]].concat()
        };
        let head = [&[DATA | 0x80, FROM_NETWORK, 0, 0][..], &OWN, &OTHER, &OTHER, &[0x20, 1, 0x80, 0]].concat();
        let read = |parts: &[u8]| Data::read(&[&head[..], parts].concat(), OTHER).map(|data| data.packets);
        let whole = [part(b"first"), part(b"payload")].concat();
        let first = [&OWN[..], &FAR, &[8, 0], b"first"].concat();
        assert_eq!(read(&whole), Some(std::vec![first, ethernet(OWN, FAR)]));
        assert_eq!(read(&whole[..whole.len() - 4]), None);
        assert_eq!(read(&[&ENVELOPE[..], &[8, 0], &[0; 20]].concat()), None);
    }

    #[test]
    fn everything_else_is_left_out() {
        let good = received(true, &[]);
        assert_eq!(Data::read(&good, FAR), None);
        for (place, value) in [(0, 0x48), (0, 0x80), (1, 0x41), (1, 0x46), (22, 0x21), (27, 0x40), (32, 0)] {
            let mut other = good.clone();
            other[place] = value;
            assert_eq!(Data::read(&other, OTHER), None, "byte {place}");
        }
        for len in 0..HEAD + COUNTER + 6 {
            assert_eq!(Data::read(&good[..len], OTHER), None);
        }
    }
}
