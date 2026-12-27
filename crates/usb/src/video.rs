pub mod controls;

use alloc::vec::Vec;

use crate::request::Setup;

pub const CLASS: u8 = 0x0E;
const CONTROL: u8 = 1;
const STREAMING: u8 = 2;

const INTERFACE: u8 = 4;
const ENDPOINT: u8 = 5;
const VIDEO: u8 = 0x24;

const HEADER: u8 = 1;
const UNCOMPRESSED: u8 = 4;
const UNCOMPRESSED_FRAME: u8 = 5;
const JPEG: u8 = 6;
const JPEG_FRAME: u8 = 7;

const JPEG_NAME: [u8; 4] = *b"MJPG";

pub const INTERVALS_PER_SECOND: u32 = 10_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Size {
    number: u8,
    pub width: u16,
    pub height: u16,
    pub most_bytes: u32,
    pub usual_interval: u32,
    pub intervals: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Format {
    number: u8,
    pub name: [u8; 4],
    pub bits_per_pixel: u8,
    pub sizes: Vec<Size>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
    number: u8,
    pub packet: u16,
    pub packets: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Camera {
    pub formats: Vec<Format>,
    interface: u8,
    pub endpoint: u8,
    shares: Vec<Share>,
    version: u16,
}

fn word(bytes: &[u8], at: usize) -> Option<u16> {
    bytes.get(at..)?.first_chunk().map(|bytes| u16::from_le_bytes(*bytes))
}

fn long(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..)?.first_chunk().map(|bytes| u32::from_le_bytes(*bytes))
}

fn descriptors(mut bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    core::iter::from_fn(move || {
        let len = usize::from(*bytes.first()?);
        let (one, rest) = bytes.split_at_checked(len).filter(|(one, _)| one.len() >= 2)?;
        bytes = rest;
        Some(one)
    })
}

fn push<T>(items: &mut Vec<T>, item: T) -> Option<()> {
    items.try_reserve(1).ok()?;
    items.push(item);
    Some(())
}

impl Size {
    fn read(bytes: &[u8]) -> Option<Self> {
        const FIRST_INTERVAL: usize = 26;
        const SMALLEST_AND_LARGEST: usize = 2;
        let count = usize::from(*bytes.get(25)?);
        let mut intervals = Vec::new();
        for index in 0..if count == 0 { SMALLEST_AND_LARGEST } else { count } {
            push(&mut intervals, long(bytes, FIRST_INTERVAL + index * 4)?)?;
        }
        Some(Self {
            number: bytes[3],
            width: word(bytes, 5)?,
            height: word(bytes, 7)?,
            most_bytes: long(bytes, 17)?,
            usual_interval: long(bytes, 21)?,
            intervals,
        })
    }

    pub fn interval_near(&self, wanted: u32) -> u32 {
        self.intervals.iter().copied().min_by_key(|interval| interval.abs_diff(wanted)).unwrap_or(self.usual_interval)
    }
}

impl Format {
    fn read(bytes: &[u8]) -> Option<Self> {
        const NAME: usize = 5;
        let number = *bytes.get(3)?;
        let (name, bits_per_pixel) = match bytes[2] {
            UNCOMPRESSED => (*bytes.get(NAME..)?.first_chunk()?, *bytes.get(21)?),
            JPEG => (JPEG_NAME, 0),
            _ => return None,
        };
        let name = if name == *b"YUY2" { *b"YUYV" } else { name };
        Some(Self { number, name, bits_per_pixel, sizes: Vec::new() })
    }

    pub fn is_compressed(&self) -> bool {
        self.bits_per_pixel == 0
    }
}

impl Share {
    fn read(number: u8, endpoint: &[u8]) -> Option<Self> {
        let packets_and_size = word(endpoint, 4)?;
        Some(Self { number, packet: packets_and_size & 0x7FF, packets: (packets_and_size >> 11 & 3) as u8 + 1 })
    }

    pub fn bytes(&self) -> u32 {
        u32::from(self.packet) * u32::from(self.packets)
    }
}

impl Camera {
    pub fn read(configuration: &[u8]) -> Option<Self> {
        const IS_INPUT: u8 = 0x80;
        const KIND_OF_TRANSFER: u8 = 3;
        const ISOCHRONOUS: u8 = 1;
        let mut own = Self { formats: Vec::new(), interface: 0, endpoint: 0, shares: Vec::new(), version: 0 };
        let (mut subclass, mut alternate) = (0, 0);
        for bytes in descriptors(configuration) {
            match (bytes[1], bytes.get(2).copied()?) {
                (INTERFACE, number) => {
                    subclass = if bytes.get(5) == Some(&CLASS) { *bytes.get(6)? } else { 0 };
                    alternate = bytes[3];
                    if subclass == STREAMING {
                        own.interface = number;
                    }
                }
                (VIDEO, HEADER) if subclass == CONTROL => own.version = word(bytes, 3)?,
                (VIDEO, UNCOMPRESSED | JPEG) if subclass == STREAMING => push(&mut own.formats, Format::read(bytes)?)?,
                (VIDEO, UNCOMPRESSED_FRAME | JPEG_FRAME) if subclass == STREAMING => {
                    push(&mut own.formats.last_mut()?.sizes, Size::read(bytes)?)?;
                }
                (ENDPOINT, address) if subclass == STREAMING => {
                    let is_wanted = address & IS_INPUT != 0 && bytes.get(3)? & KIND_OF_TRANSFER == ISOCHRONOUS;
                    if is_wanted && alternate != 0 {
                        own.endpoint = address & !IS_INPUT;
                        push(&mut own.shares, Share::read(alternate, bytes)?)?;
                    }
                }
                _ => {}
            }
        }
        own.formats.retain(|format| !format.sizes.is_empty());
        (!own.formats.is_empty() && !own.shares.is_empty()).then_some(own)
    }

    pub fn share_for(&self, bytes: u32) -> Option<Share> {
        let enough = self.shares.iter().filter(|share| share.bytes() >= bytes);
        enough.min_by_key(|share| share.bytes()).or(self.shares.iter().max_by_key(|share| share.bytes())).copied()
    }

    pub fn use_share(&self, share: Option<Share>) -> Setup {
        const TO_INTERFACE: u8 = 0x01;
        const SET_INTERFACE: u8 = 11;
        [TO_INTERFACE, SET_INTERFACE, share.map_or(0, |share| share.number), 0, self.interface, 0, 0, 0]
    }

    fn request(&self, kind: u8, request: u8, what: u8) -> Setup {
        [kind, request, 0, what, self.interface, 0, Wish::len(self.version) as u8, 0]
    }

    pub fn propose(&self) -> Setup {
        self.request(TO_CAMERA, SET, PROPOSAL)
    }

    pub fn proposal(&self) -> Setup {
        self.request(FROM_CAMERA, GET, PROPOSAL)
    }

    pub fn decide(&self) -> Setup {
        self.request(TO_CAMERA, SET, DECISION)
    }

    pub fn wish(&self, format: &Format, size: &Size, interval: u32) -> Wish {
        const KEEPS_INTERVAL: u8 = 1;
        let mut bytes = [0; Wish::MOST];
        (bytes[0], bytes[2], bytes[3]) = (KEEPS_INTERVAL, format.number, size.number);
        bytes[4..8].copy_from_slice(&interval.to_le_bytes());
        Wish { bytes, len: Wish::len(self.version) }
    }
}

const TO_CAMERA: u8 = 0x21;
const FROM_CAMERA: u8 = 0xA1;
const SET: u8 = 0x01;
const GET: u8 = 0x81;
const PROPOSAL: u8 = 1;
const DECISION: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wish {
    bytes: [u8; Self::MOST],
    len: usize,
}

impl Wish {
    const MOST: usize = 48;

    const fn len(version: u16) -> usize {
        match version {
            0..0x0110 => 26,
            0x0110..0x0150 => 34,
            _ => Self::MOST,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes[..self.len]
    }

    pub fn most_bytes(&self) -> u32 {
        long(&self.bytes, 18).unwrap_or(0)
    }

    pub fn bytes_per_transfer(&self) -> u32 {
        long(&self.bytes, 22).unwrap_or(0)
    }

    pub fn interval(&self) -> u32 {
        long(&self.bytes, 4).unwrap_or(0)
    }
}

pub trait Pictures {
    fn add(&mut self, data: &[u8]);
    fn finish(&mut self, is_whole: bool);
}

/// A camera turns a bit around with each new picture, so that a lost end is noticed.
#[derive(Default)]
pub struct Assembler {
    turn: Option<bool>,
    has_data: bool,
    is_damaged: bool,
}

impl Assembler {
    fn finish(&mut self, pictures: &mut impl Pictures) {
        if core::mem::take(&mut self.has_data) {
            pictures.finish(!self.is_damaged);
        }
        self.is_damaged = false;
    }

    pub fn lose(&mut self) {
        self.is_damaged = true;
    }

    pub fn take(&mut self, payload: &[u8], pictures: &mut impl Pictures) {
        const TURN: u8 = 1 << 0;
        const ENDS: u8 = 1 << 1;
        const HAS_FAILED: u8 = 1 << 6;
        let Some(&[len, flags]) = payload.first_chunk() else { return };
        let Some(data) = payload.get(usize::from(len).max(2)..) else { return self.lose() };
        let turn = Some(flags & TURN != 0);
        if self.turn.is_some() && self.turn != turn {
            self.finish(pictures);
        }
        if flags & HAS_FAILED != 0 {
            self.lose();
        }
        if !data.is_empty() {
            pictures.add(data);
            self.has_data = true;
        }
        self.turn = turn;
        if flags & ENDS != 0 {
            self.finish(pictures);
            self.turn = turn.map(|turn| !turn);
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    const LAPTOP: &[u8] = include_bytes!("../../../tests/usb/laptop-camera.bin");

    #[test]
    fn the_camera_of_a_laptop_says_what_it_can_do() {
        let camera = Camera::read(LAPTOP).unwrap();
        let shown: Vec<_> = camera.formats.iter().map(|format| (format.name, format.sizes.len())).collect();
        assert_eq!(shown, [(*b"YUYV", 9), (*b"MJPG", 3)]);
        assert!(camera.formats[1].is_compressed() && !camera.formats[0].is_compressed());
        let size = &camera.formats[1].sizes[2];
        assert_eq!((size.width, size.height, size.most_bytes), (1280, 720, 1_843_200));
        assert_eq!((size.intervals.as_slice(), size.interval_near(1)), (&[333_333][..], 333_333));
        assert_eq!((camera.endpoint, camera.shares.len()), (1, 11));
        assert_eq!(camera.share_for(1000), Some(Share { number: 7, packet: 640, packets: 2 }));
        assert_eq!(camera.share_for(3060).map(|share| share.bytes()), Some(3060));
        assert_eq!(camera.share_for(9000).map(|share| share.number), Some(11));
        assert_eq!(camera.use_share(camera.share_for(100)), [1, 11, 1, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn a_wish_is_as_long_as_the_camera_expects() {
        let camera = Camera::read(LAPTOP).unwrap();
        let format = &camera.formats[1];
        let wish = camera.wish(format, &format.sizes[0], 333_333);
        assert_eq!(wish.bytes().len(), 26);
        assert_eq!(wish.bytes()[..8], [1, 0, 2, 7, 0x15, 0x16, 0x05, 0]);
        assert_eq!(camera.propose(), [0x21, 1, 0, 1, 1, 0, 26, 0]);
        assert_eq!(camera.proposal(), [0xA1, 0x81, 0, 1, 1, 0, 26, 0]);
        assert_eq!(camera.decide(), [0x21, 1, 0, 2, 1, 0, 26, 0]);
        assert_eq!([0x0100, 0x0110, 0x0150].map(Wish::len), [26, 34, 48]);
    }

    #[test]
    fn a_damaged_description_is_no_camera() {
        for len in 0..LAPTOP.len() {
            _ = Camera::read(&LAPTOP[..len]);
        }
        for at in 0..LAPTOP.len() {
            let mut damaged = LAPTOP.to_vec();
            damaged[at] ^= 0xFF;
            _ = Camera::read(&damaged);
        }
        assert_eq!(Camera::read(&LAPTOP[..100]), None);
    }

    #[derive(Default)]
    struct Album {
        open: Vec<u8>,
        done: Vec<(Vec<u8>, bool)>,
    }

    impl Pictures for Album {
        fn add(&mut self, data: &[u8]) {
            self.open.extend_from_slice(data);
        }

        fn finish(&mut self, is_whole: bool) {
            self.done.push((core::mem::take(&mut self.open), is_whole));
        }
    }

    fn assembled(payloads: &[&[u8]]) -> Vec<(Vec<u8>, bool)> {
        let (mut assembler, mut album) = (Assembler::default(), Album::default());
        payloads.iter().for_each(|payload| assembler.take(payload, &mut album));
        album.done
    }

    #[test]
    fn pictures_end_with_their_mark_or_with_the_next_one() {
        let marked: [&[u8]; 4] = [&[2, 0, 1, 2], &[], &[3, 0, 9, 3], &[2, 2, 4]];
        assert_eq!(assembled(&marked), [(vec![1, 2, 3, 4], true)]);
        let unmarked: [&[u8]; 4] = [&[2, 0, 1], &[2, 1, 2], &[2, 1, 3], &[2, 0, 4]];
        assert_eq!(assembled(&unmarked), [(vec![1], true), (vec![2, 3], true)]);
        let empty_end: [&[u8]; 3] = [&[2, 0, 1], &[2, 2], &[2, 1]];
        assert_eq!(assembled(&empty_end), [(vec![1], true)]);
    }

    #[test]
    fn a_picture_with_a_failure_is_marked() {
        let failed: [&[u8]; 4] = [&[2, 0, 1], &[2, 0x40, 2], &[2, 2, 3], &[2, 3, 4]];
        assert_eq!(assembled(&failed), [(vec![1, 2, 3], false), (vec![4], true)]);
        assert_eq!(assembled(&[&[200, 0, 1], &[2, 2, 5]]), [(vec![5], false)]);
    }
}
