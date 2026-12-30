use alloc::vec::Vec;

use crate::tcp::{Flags, Options, Ranges, Segment, Sequence};
use crate::{Address, Mac, address_at, put, u16_at, u32_at};

pub const LARGEST_FRAME: usize = 1514;
const EVERYONE: Mac = [0xFF; 6];

const LINK: usize = 14;
const IP: usize = 20;
const TCP: usize = 20;
pub const UDP: usize = 8;
const ECHO: usize = 8;
const ECHO_NUMBER: usize = 4;
const UNDELIVERED: u8 = 3;
const NOBODY_AT_PORT: u8 = 3;
const TOO_LARGE: u8 = 4;
/// RFC 792: this much of the message has the ports of both sides.
const KEPT_OF_MESSAGE: usize = 8;
const ARP: usize = 28;

const IS_IP: u16 = 0x0800;
const IS_ARP: u16 = 0x0806;
const ETHERNET: u16 = 1;
const ARP_REQUEST: u16 = 1;
const ARP_REPLY: u16 = 2;
pub const ICMP: u8 = 1;
pub const IS_TCP: u8 = 6;
pub const IS_UDP: u8 = 17;
const DO_NOT_SPLIT: u16 = 0x4000;
const MORE_PARTS: u16 = 0x2000;
const PLACE_OF_PART: u16 = 0x1FFF;
const PLACE_STEP: usize = 8;
const LARGEST_PART: usize = 1480;
pub const LARGEST_DATAGRAM: usize = 65_507;

const LONGEST_OPTIONS: usize = 40;
const END_OF_OPTIONS: u8 = 0;
const FILLER: u8 = 1;
const SEGMENT_SIZE: u8 = 2;
const WINDOW_SHIFT: u8 = 3;
const TAKES_RANGES: u8 = 4;
const RANGES: u8 = 5;
const RANGE: usize = 8;

pub struct Frame {
    bytes: [u8; LARGEST_FRAME],
    len: usize,
}

impl Frame {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    fn new(from: Mac, to: Mac, kind: u16, len: usize) -> Self {
        let mut frame = Self { bytes: [0; LARGEST_FRAME], len: LINK + len };
        put(&mut frame.bytes, 0, &to);
        put(&mut frame.bytes, 6, &from);
        put(&mut frame.bytes, 12, &kind.to_be_bytes());
        frame
    }

    fn content(&mut self) -> &mut [u8] {
        &mut self.bytes[LINK..self.len]
    }

    pub fn ask_for(own_mac: Mac, own: Address, wanted: Address) -> Self {
        Self::arp(ARP_REQUEST, own_mac, own, EVERYONE, [0; 6], wanted)
    }

    pub fn answer(own_mac: Mac, own: Address, request: &Arp) -> Self {
        Self::arp(ARP_REPLY, own_mac, own, request.from_mac, request.from_mac, request.from)
    }

    fn arp(kind: u16, own_mac: Mac, own: Address, to: Mac, wanted_mac: Mac, wanted: Address) -> Self {
        let mut frame = Self::new(own_mac, to, IS_ARP, ARP);
        let content = frame.content();
        put(content, 0, &ETHERNET.to_be_bytes());
        put(content, 2, &IS_IP.to_be_bytes());
        put(content, 4, &[6, 4]);
        put(content, 6, &kind.to_be_bytes());
        put(content, 8, &own_mac);
        put(content, 14, &own.0);
        put(content, 18, &wanted_mac);
        put(content, 24, &wanted.0);
        frame
    }

    fn ip(route: &Route, protocol: u8, number: u16, options: u16, len: usize) -> Self {
        let mut frame = Self::new(route.own_mac, route.mac, IS_IP, IP + len);
        let header = &mut frame.content()[..IP];
        header[0] = 0x45;
        put(header, 2, &((IP + len) as u16).to_be_bytes());
        put(header, 4, &number.to_be_bytes());
        put(header, 6, &options.to_be_bytes());
        header[1] = route.marks.service;
        header[8] = route.marks.hops;
        header[9] = protocol;
        put(header, 12, &route.own.0);
        put(header, 16, &route.to.0);
        let sum = checksum(&[header]);
        put(header, 10, &sum.to_be_bytes());
        frame
    }

    pub fn echo(route: &Route, id: u16, sequence: u16) -> Self {
        const REQUEST: u8 = 8;
        let mut frame = Self::ip(route, ICMP, sequence, 0, ECHO);
        let message = &mut frame.content()[IP..];
        message[0] = REQUEST;
        put(message, 4, &id.to_be_bytes());
        put(message, 6, &sequence.to_be_bytes());
        let sum = checksum(&[message]);
        put(message, 2, &sum.to_be_bytes());
        frame
    }

    /// The number in the question belongs to this side, and the answer brings it back.
    pub fn echo_with(route: &Route, id: u16, question: &[u8]) -> Option<Self> {
        const REQUEST: [u8; 2] = [8, 0];
        if !question.starts_with(&REQUEST) || question.len() < ECHO || LINK + IP + question.len() > LARGEST_FRAME {
            return None;
        }
        let mut frame = Self::ip(route, ICMP, id, 0, question.len());
        let message = &mut frame.content()[IP..];
        put(message, 0, question);
        put(message, 2, &[0, 0]);
        put(message, 4, &id.to_be_bytes());
        let sum = checksum(&[message]);
        put(message, 2, &sum.to_be_bytes());
        Some(frame)
    }

    pub fn echo_reply(route: &Route, sent: &[u8]) -> Option<Self> {
        let len = ECHO_NUMBER + sent.len();
        if LINK + IP + len > LARGEST_FRAME {
            return None;
        }
        let mut frame = Self::ip(route, ICMP, 0, 0, len);
        let message = &mut frame.content()[IP..];
        put(message, ECHO_NUMBER, sent);
        let sum = checksum(&[message]);
        put(message, 2, &sum.to_be_bytes());
        Some(frame)
    }

    pub fn nobody_at_port(route: &Route, start: &[u8]) -> Option<Self> {
        let len = ECHO + start.len();
        if LINK + IP + len > LARGEST_FRAME {
            return None;
        }
        let mut frame = Self::ip(route, ICMP, 0, 0, len);
        let message = &mut frame.content()[IP..];
        put(message, 0, &[UNDELIVERED, NOBODY_AT_PORT]);
        put(message, ECHO, start);
        let sum = checksum(&[message]);
        put(message, 2, &sum.to_be_bytes());
        Some(frame)
    }

    pub fn udp(route: &Route, number: u16, from_port: u16, to_port: u16, data: &[u8]) -> Option<Self> {
        let len = UDP + data.len();
        if LINK + IP + len > LARGEST_FRAME {
            return None;
        }
        let mut frame = Self::ip(route, IS_UDP, number, 0, len);
        let message = &mut frame.content()[IP..];
        put(message, 0, &from_port.to_be_bytes());
        put(message, 2, &to_port.to_be_bytes());
        put(message, 4, &(len as u16).to_be_bytes());
        put(message, UDP, data);
        Some(frame)
    }

    /// The ends of a UDP message are only in the first part.
    pub fn udp_in_parts(
        route: &Route,
        number: u16,
        from_port: u16,
        to_port: u16,
        data: &[u8],
    ) -> Option<impl Iterator<Item = Self> + use<>> {
        let len = UDP + data.len();
        let mut message = Vec::new();
        (data.len() <= LARGEST_DATAGRAM && message.try_reserve_exact(len).is_ok()).then_some(())?;
        [from_port, to_port, len as u16, 0].iter().for_each(|word| message.extend_from_slice(&word.to_be_bytes()));
        message.extend_from_slice(data);
        let route = *route;
        let mut start = 0;
        Some(core::iter::from_fn(move || {
            let part = message.get(start..(start + LARGEST_PART).min(len)).filter(|part| !part.is_empty())?;
            let more = if start + part.len() < len { MORE_PARTS } else { 0 };
            let mut frame = Self::ip(&route, IS_UDP, number, more | (start / PLACE_STEP) as u16, part.len());
            put(frame.content(), IP, part);
            start += part.len();
            Some(frame)
        }))
    }

    pub fn tcp(route: &Route, number: u16, segment: &Segment) -> Self {
        let (options, options_len) = write_options(segment);
        let start = TCP + options_len;
        let len = start + segment.data.len();
        let mut frame = Self::ip(route, IS_TCP, number, DO_NOT_SPLIT, len);
        let message = &mut frame.content()[IP..];
        put(message, 0, &segment.from_port.to_be_bytes());
        put(message, 2, &segment.to_port.to_be_bytes());
        put(message, 4, &segment.sequence.0.to_be_bytes());
        put(message, 8, &segment.acknowledged.0.to_be_bytes());
        message[12] = ((start / 4) << 4) as u8;
        message[13] = segment.flags.0;
        put(message, 14, &segment.window.to_be_bytes());
        put(message, TCP, &options[..options_len]);
        put(message, start, segment.data);
        let sum = checksum_with_ends(route.own, route.to, IS_TCP, message);
        put(message, 16, &sum.to_be_bytes());
        frame
    }
}

fn write_options(segment: &Segment) -> ([u8; LONGEST_OPTIONS], usize) {
    let (mut all, mut len) = ([0; LONGEST_OPTIONS], 0);
    let mut add = |option: &[u8]| {
        put(&mut all, len, option);
        len += option.len();
    };
    let Options { largest_segment, window_shift, takes_ranges, ranges } = segment.options;
    if segment.flags.has(Flags::SYN) && segment.data.is_empty() {
        if let Some([high, low]) = largest_segment.map(u16::to_be_bytes) {
            add(&[SEGMENT_SIZE, 4, high, low]);
        }
        if let Some(shift) = window_shift {
            add(&[FILLER, WINDOW_SHIFT, 3, shift]);
        }
        if takes_ranges {
            add(&[FILLER, FILLER, TAKES_RANGES, 2]);
        }
    }
    let count = ranges.iter().flatten().count();
    if count > 0 {
        add(&[FILLER, FILLER, RANGES, (2 + count * RANGE) as u8]);
        for (start, end) in ranges.into_iter().flatten() {
            add(&start.0.to_be_bytes());
            add(&end.0.to_be_bytes());
        }
    }
    (all, len)
}

fn read_ranges(content: &[u8]) -> Ranges {
    let mut ranges =
        content.as_chunks::<RANGE>().0.iter().map(|range| (Sequence(u32_at(range, 0)), Sequence(u32_at(range, 4))));
    core::array::from_fn(|_| ranges.next())
}

fn read_options(mut bytes: &[u8]) -> Options {
    let mut options = Options::default();
    while let [kind, rest @ ..] = bytes {
        bytes = match *kind {
            END_OF_OPTIONS => break,
            FILLER => rest,
            _ => {
                let len = rest.first().map_or(0, |&len| usize::from(len));
                let (Some(content), Some(after)) = (bytes.get(2..len), bytes.get(len..)) else { break };
                match (*kind, content) {
                    (SEGMENT_SIZE, &[high, low]) => options.largest_segment = Some(u16::from_be_bytes([high, low])),
                    (WINDOW_SHIFT, &[shift]) => options.window_shift = Some(shift),
                    (TAKES_RANGES, []) => options.takes_ranges = true,
                    (RANGES, content) => options.ranges = read_ranges(content),
                    _ => {}
                }
                after
            }
        };
    }
    options
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marks {
    pub hops: u8,
    pub service: u8,
}

impl Marks {
    pub const USUAL: Self = Self { hops: 64, service: 0 };
}

#[derive(Clone, Copy)]
pub struct Route {
    pub marks: Marks,
    pub own_mac: Mac,
    pub own: Address,
    pub mac: Mac,
    pub to: Address,
}

fn checksum(parts: &[&[u8]]) -> u16 {
    let mut sum = 0;
    for part in parts {
        let (pairs, last) = part.as_chunks::<2>();
        sum += pairs.iter().map(|&pair| u32::from(u16::from_be_bytes(pair))).sum::<u32>();
        sum += last.iter().map(|&byte| u32::from(byte) << 8).sum::<u32>();
    }
    while sum > 0xFFFF {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

pub(crate) fn checksum_with_ends(from: Address, to: Address, protocol: u8, message: &[u8]) -> u16 {
    let len = (message.len() as u16).to_be_bytes();
    checksum(&[&from.0, &to.0, &[0, protocol], &len, message])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arp {
    pub is_request: bool,
    pub from_mac: Mac,
    pub from: Address,
    pub to: Address,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Content<'a> {
    EchoRequest { sent: &'a [u8] },
    EchoReply { id: u16, sequence: u16, message: &'a [u8] },
    Undelivered(Undelivered),
    Udp { from_port: u16, to_port: u16, data: &'a [u8] },
    Tcp(Segment<'a>),
    Part(Part<'a>),
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    NobodyAtPort,
    TooLargeFor { mtu: u16 },
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Undelivered {
    pub why: Why,
    pub protocol: u8,
    pub from: (Address, u16),
    pub to: (Address, u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part<'a> {
    pub number: u16,
    pub start: usize,
    pub is_last: bool,
    pub data: &'a [u8],
}

#[derive(Debug, PartialEq, Eq)]
pub struct Packet<'a> {
    pub from_mac: Mac,
    pub from: Address,
    pub to: Address,
    pub protocol: u8,
    pub marks: Marks,
    pub start: &'a [u8],
    pub content: Content<'a>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Received<'a> {
    Arp(Arp),
    Ip(Packet<'a>),
}

/// What is damaged is as good as lost: whoever sent it sends it again.
pub fn parse(frame: &[u8]) -> Option<Received<'_>> {
    let (link, content) = frame.split_at_checked(LINK)?;
    let from_mac = [link[6], link[7], link[8], link[9], link[10], link[11]];
    match u16_at(link, 12) {
        IS_ARP => parse_arp(content).map(Received::Arp),
        IS_IP => parse_ip(from_mac, content).map(Received::Ip),
        _ => None,
    }
}

fn parse_arp(content: &[u8]) -> Option<Arp> {
    let content = content.get(..ARP)?;
    let kind = u16_at(content, 6);
    let from_mac = [content[8], content[9], content[10], content[11], content[12], content[13]];
    let (from, to) = (address_at(content, 14), address_at(content, 24));
    matches!(kind, ARP_REQUEST | ARP_REPLY).then_some(Arp { is_request: kind == ARP_REQUEST, from_mac, from, to })
}

fn parse_ip(from_mac: Mac, packet: &[u8]) -> Option<Packet<'_>> {
    let header_len = usize::from(packet.first()? & 0x0F) * 4;
    let header = packet.get(..header_len).filter(|_| packet[0] >> 4 == 4 && header_len >= IP)?;
    let message = packet.get(header_len..u16_at(header, 2).into())?;
    if checksum(&[header]) != 0 {
        return None;
    }
    let (from, to, protocol) = (address_at(header, 12), address_at(header, 16), header[9]);
    let split = u16_at(header, 6);
    let content = if split & (MORE_PARTS | PLACE_OF_PART) == 0 {
        message_of(from, to, protocol, message)?
    } else {
        let start = usize::from(split & PLACE_OF_PART) * PLACE_STEP;
        Content::Part(Part { number: u16_at(header, 4), start, is_last: split & MORE_PARTS == 0, data: message })
    };
    let marks = Marks { hops: header[8], service: header[1] };
    let start = &packet[..(header_len + KEPT_OF_MESSAGE).min(packet.len())];
    Some(Packet { from_mac, from, to, protocol, marks, start, content })
}

pub fn message_of(from: Address, to: Address, protocol: u8, message: &[u8]) -> Option<Content<'_>> {
    Some(match protocol {
        ICMP => parse_echo(message)?,
        IS_UDP => parse_udp(from, to, message)?,
        IS_TCP => Content::Tcp(parse_tcp(from, to, message)?),
        _ => Content::Other,
    })
}

fn parse_echo(message: &[u8]) -> Option<Content<'_>> {
    const REPLY: u8 = 0;
    const REQUEST: u8 = 8;
    let header = message.get(..ECHO).filter(|_| checksum(&[message]) == 0)?;
    Some(match header[0] {
        REPLY => Content::EchoReply { id: u16_at(header, 4), sequence: u16_at(header, 6), message },
        REQUEST => Content::EchoRequest { sent: &message[ECHO_NUMBER..] },
        UNDELIVERED => parse_undelivered(header, &message[ECHO..]).map_or(Content::Other, Content::Undelivered),
        _ => Content::Other,
    })
}

fn parse_undelivered(header: &[u8], packet: &[u8]) -> Option<Undelivered> {
    let header_len = usize::from(packet.first()? & 0x0F) * 4;
    let ports = packet.get(header_len..header_len + 4).filter(|_| header_len >= IP)?;
    let why = match header[1] {
        NOBODY_AT_PORT => Why::NobodyAtPort,
        TOO_LARGE => Why::TooLargeFor { mtu: u16_at(header, 6) },
        _ => Why::Other,
    };
    let (from, to) = ((address_at(packet, 12), u16_at(ports, 0)), (address_at(packet, 16), u16_at(ports, 2)));
    Some(Undelivered { why, protocol: packet[9], from, to })
}

fn parse_udp(from: Address, to: Address, message: &[u8]) -> Option<Content<'_>> {
    let header = message.get(..UDP)?;
    let message = message.get(..u16_at(header, 4).into())?;
    let is_right = u16_at(header, 6) == 0 || checksum_with_ends(from, to, IS_UDP, message) == 0;
    let data = message.get(UDP..).filter(|_| is_right)?;
    Some(Content::Udp { from_port: u16_at(header, 0), to_port: u16_at(header, 2), data })
}

fn parse_tcp(from: Address, to: Address, message: &[u8]) -> Option<Segment<'_>> {
    let header = message.get(..TCP).filter(|_| checksum_with_ends(from, to, IS_TCP, message) == 0)?;
    let header_len = usize::from(header[12] >> 4) * 4;
    Some(Segment {
        from_port: u16_at(header, 0),
        to_port: u16_at(header, 2),
        sequence: Sequence(u32_at(header, 4)),
        acknowledged: Sequence(u32_at(header, 8)),
        flags: Flags(header[13]),
        window: u16_at(header, 14),
        options: read_options(message.get(TCP..header_len)?),
        data: &message[header_len..],
    })
}
