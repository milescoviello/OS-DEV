use crate::{Address, half};

pub const HEAD: usize = 24;
const MANAGEMENT: u8 = 0b00;
const PROBE_ANSWER: u8 = 5;
const BEACON: u8 = 8;

const NAME: u8 = 0;
const CHANNEL: u8 = 3;
const SECURITY: u8 = 48;
const HIGH_THROUGHPUT: u8 = 61;
const OF_VENDOR: u8 = 221;

pub struct Elements<'a>(pub &'a [u8]);

impl<'a> Iterator for Elements<'a> {
    type Item = (u8, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let &[kind, len, ref rest @ ..] = self.0 else { return None };
        let data = rest.get(..len.into())?;
        self.0 = &rest[len.into()..];
        Some((kind, data))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    Open,
    Wpa2,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Announcement<'a> {
    pub name: &'a [u8],
    pub address: Address,
    pub channel: Option<u8>,
    pub security: Security,
    pub beacon_interval: u16,
    pub elements: &'a [u8],
}

const RSN: [u8; 3] = [0x00, 0x0F, 0xAC];
const CCMP: u8 = 4;
const PASSWORD: u8 = 2;

fn has_wpa2(security: &[u8]) -> Option<bool> {
    let suites = |at: usize| {
        let count = usize::from(half(security.get(at..)?)?);
        let list = security.get(at + 2..at + 2 + count * 4)?.as_chunks::<4>().0;
        Some((list, at + 2 + count * 4))
    };
    let has = |list: &[[u8; 4]], kind| list.iter().any(|suite| suite[..3] == RSN && suite[3] == kind);
    let is_group_known = security.get(2..6)? == [RSN[0], RSN[1], RSN[2], CCMP];
    let (pairs, next) = suites(6)?;
    let (keys, _) = suites(next)?;
    Some(is_group_known && has(pairs, CCMP) && has(keys, PASSWORD))
}

impl<'a> Announcement<'a> {
    pub fn read(frame: &'a [u8]) -> Option<Self> {
        const LONGEST_NAME: usize = 32;
        const NEEDS_KEY: u16 = 1 << 4;
        const FIXED: usize = 12;
        const FIRST_WPA: [u8; 4] = [0x00, 0x50, 0xF2, 1];
        let kind = *frame.first()?;
        let is_announcement = kind >> 2 & 3 == MANAGEMENT && matches!(kind >> 4, PROBE_ANSWER | BEACON);
        let body = frame.get(HEAD..).filter(|_| is_announcement)?;
        let capabilities = half(body.get(10..)?)?;
        let elements = body.get(FIXED..)?;
        let find = |wanted| Elements(elements).find(|(kind, _)| *kind == wanted).map(|(_, data)| data);
        let name = find(NAME).filter(|name| name.len() <= LONGEST_NAME)?;
        let has_first_wpa = Elements(elements).any(|(kind, data)| kind == OF_VENDOR && data.starts_with(&FIRST_WPA));
        let security = match find(SECURITY) {
            Some(security) if has_wpa2(security) == Some(true) => Security::Wpa2,
            None if capabilities & NEEDS_KEY == 0 && !has_first_wpa => Security::Open,
            _ => Security::Other,
        };
        let channel = find(CHANNEL).or_else(|| find(HIGH_THROUGHPUT)).and_then(|data| data.first().copied());
        let address = *frame.get(16..)?.first_chunk()?;
        Some(Self { name, address, channel, security, beacon_interval: half(body.get(8..)?)?, elements })
    }
}

#[cfg(test)]
pub mod tests {
    use std::vec::Vec;

    use super::*;

    pub const WPA2: [u8; 22] =
        [48, 20, 1, 0, 0x00, 0x0F, 0xAC, 4, 1, 0, 0x00, 0x0F, 0xAC, 4, 1, 0, 0x00, 0x0F, 0xAC, 2, 0, 0];

    pub fn beacon(address: Address, name: &[u8], capabilities: u16, more: &[u8]) -> Vec<u8> {
        let mut frame = std::vec![0x80, 0, 0, 0, 255, 255, 255, 255, 255, 255];
        frame.extend([address, address].concat());
        frame.extend([0; 10]);
        frame.extend(100_u16.to_le_bytes());
        frame.extend(capabilities.to_le_bytes());
        frame.extend([NAME, name.len() as u8]);
        frame.extend(name);
        frame.extend(more);
        frame
    }

    #[test]
    fn a_beacon_tells_about_its_network() {
        let more = [&[CHANNEL, 1, 6][..], &WPA2].concat();
        let frame = beacon([1, 2, 3, 4, 5, 6], b"home", 0x11, &more);
        let network = Announcement::read(&frame).unwrap();
        assert_eq!((network.name, network.address), (&b"home"[..], [1, 2, 3, 4, 5, 6]));
        assert_eq!((network.channel, network.security, network.beacon_interval), (Some(6), Security::Wpa2, 100));
    }

    #[test]
    fn only_known_ways_to_join_are_offered() {
        let security =
            |capabilities, more: &[u8]| Announcement::read(&beacon([0; 6], b"x", capabilities, more)).unwrap().security;
        assert_eq!(security(1, &[]), Security::Open);
        assert_eq!(security(0x11, &[]), Security::Other);
        assert_eq!(security(0x11, &[OF_VENDOR, 4, 0x00, 0x50, 0xF2, 1]), Security::Other);
        for (place, value) in [(7, 2), (13, 2), (19, 1), (19, 8)] {
            let mut other = WPA2;
            other[place] = value;
            assert_eq!(security(0x11, &other), Security::Other, "{place}");
        }
        let mut cut = WPA2;
        cut[14] = 9;
        assert_eq!(security(0x11, &cut), Security::Other);
    }

    #[test]
    fn what_is_cut_or_something_else_is_no_announcement() {
        let frame = beacon([0; 6], b"name", 0x11, &WPA2);
        for len in 0..HEAD + 12 + 6 {
            assert!(Announcement::read(&frame[..len]).is_none(), "{len}");
        }
        assert!(
            (HEAD + 18..frame.len()).all(|len| Announcement::read(&frame[..len]).unwrap().security != Security::Wpa2)
        );
        let mut other = frame.clone();
        other[0] = 0x40;
        assert!(Announcement::read(&other).is_none());
        assert!(Announcement::read(&beacon([0; 6], &[b'a'; 33], 1, &[])).is_none());
    }
}
