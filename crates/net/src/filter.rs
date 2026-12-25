use core::fmt::{self, Write};

use crate::wire::{ICMP, IS_TCP, IS_UDP};

const MOST_RULES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
}

pub struct Packet {
    pub protocol: u8,
    pub from_port: u16,
    pub to_port: u16,
}

#[derive(Clone, Copy)]
struct Rule {
    drops: bool,
    direction: Option<Direction>,
    protocol: Option<u8>,
    port: Option<u16>,
    hits: u64,
}

pub struct Filter {
    rules: [Option<Rule>; MOST_RULES],
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]))
}

impl Packet {
    pub fn of(frame: &[u8]) -> Option<Self> {
        const IS_IP: u16 = 0x0800;
        const HEADER: usize = 14;
        const SMALLEST: usize = 20;
        let content = frame.get(HEADER..).filter(|_| u16_at(frame, 12) == Some(IS_IP))?;
        let header_len = usize::from(content.first()? & 0x0F) * 4;
        let protocol =
            *content.get(9).filter(|_| header_len >= SMALLEST && content.len() >= header_len.max(SMALLEST))?;
        let has_ports = matches!(protocol, IS_TCP | IS_UDP);
        let port = |at| u16_at(content, header_len + at).filter(|_| has_ports);
        let (from_port, to_port) = port(0).zip(port(2)).unwrap_or((0, 0));
        Some(Self { protocol, from_port, to_port })
    }
}

impl Rule {
    fn parse(line: &[u8]) -> Option<Self> {
        let mut words = line.split(|byte| matches!(byte, b' ' | b'\t' | b'\n')).filter(|word| !word.is_empty());
        let drops = match words.next()? {
            b"drop" => true,
            b"allow" => false,
            _ => return None,
        };
        let direction = match words.next() {
            Some(b"in") => Some(Direction::In),
            Some(b"out") => Some(Direction::Out),
            _ => None,
        };
        let protocol = match words.next() {
            Some(b"icmp") => Some(ICMP),
            Some(b"tcp") => Some(IS_TCP),
            Some(b"udp") => Some(IS_UDP),
            _ => None,
        };
        let digits = words.next().unwrap_or_default().iter().take_while(|byte| byte.is_ascii_digit());
        let port = digits.fold(0u16, |port, digit| port.saturating_mul(10).saturating_add(u16::from(digit - b'0')));
        Some(Self { drops, direction, protocol, port: Some(port).filter(|&port| port != 0), hits: 0 })
    }

    fn is_about(&self, direction: Direction, packet: &Packet) -> bool {
        self.direction.is_none_or(|wanted| wanted == direction)
            && self.protocol.is_none_or(|wanted| wanted == packet.protocol)
            && self.port.is_none_or(|wanted| wanted == packet.to_port)
    }
}

impl Filter {
    pub const fn new() -> Self {
        Self { rules: [None; MOST_RULES] }
    }

    pub fn is_empty(&self) -> bool {
        self.rules[0].is_none()
    }

    pub fn allows(&mut self, direction: Direction, packet: &Packet) -> bool {
        let Some(rule) = self.rules.iter_mut().flatten().find(|rule| rule.is_about(direction, packet)) else {
            return true;
        };
        rule.hits += 1;
        !rule.drops
    }

    pub fn control(&mut self, line: &[u8]) {
        if line.trim_ascii() == b"flush" {
            *self = Self::new();
        } else if let (Some(place), Some(rule)) =
            (self.rules.iter_mut().find(|place| place.is_none()), Rule::parse(line))
        {
            *place = Some(rule);
        }
    }

    pub fn print(&self, out: &mut impl Write) -> fmt::Result {
        writeln!(out, "packet filter (first-match; default allow)")?;
        if self.is_empty() {
            writeln!(out, "  (no rules)")?;
        }
        for Rule { drops, direction, protocol, port, hits } in self.rules.iter().flatten() {
            let action = if *drops { "DROP " } else { "ALLOW" };
            let direction = match direction {
                Some(Direction::In) => "in  ",
                Some(Direction::Out) => "out ",
                None => "both",
            };
            let protocol = match *protocol {
                Some(ICMP) => "icmp",
                Some(IS_TCP) => "tcp ",
                Some(IS_UDP) => "udp ",
                _ => "any ",
            };
            write!(out, "  {action} {direction} {protocol}")?;
            if let Some(port) = port {
                write!(out, " port {port}")?;
            }
            writeln!(out, "  hits={hits}")?;
        }
        Ok(())
    }
}

impl Default for Filter {
    fn default() -> Self {
        Self::new()
    }
}
