#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod clock;
pub mod dhcp;
pub mod dns;
pub mod filter;
pub mod netlink;
pub mod parts;
pub mod tcp;
#[cfg(test)]
mod tests;
pub mod tftp;
pub mod wire;

use core::fmt;

pub type Mac = [u8; 6];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Address(pub [u8; 4]);

impl Address {
    pub const NONE: Self = Self([0; 4]);
    pub const THIS_COMPUTER: Self = Self([127, 0, 0, 1]);
    pub const EVERYONE: Self = Self([255; 4]);

    /// As the address of a socket, `NONE` stands for every address of this computer.
    pub fn takes_in(self, to: Self) -> bool {
        self == Self::NONE || self == to
    }

    pub fn parse(text: &[u8]) -> Option<Self> {
        let mut address = [0; 4];
        let mut parts = text.split(|&byte| byte == b'.');
        for part in &mut address {
            let digits = parts.next().filter(|digits| !digits.is_empty() && digits.iter().all(u8::is_ascii_digit))?;
            *part = core::str::from_utf8(digits).ok()?.parse().ok()?;
        }
        parts.next().is_none().then_some(Self(address))
    }

    pub fn is_loopback(self) -> bool {
        self.0[0] == 127
    }

    pub fn is_in_the_net_of(self, other: Self, mask: Self) -> bool {
        self.0.iter().zip(other.0).zip(mask.0).all(|((a, b), mask)| a & mask == b & mask)
    }
}

impl fmt::Display for Address {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        let [a, b, c, d] = self.0;
        write!(out, "{a}.{b}.{c}.{d}")
    }
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from(u16_at(bytes, at)) << 16 | u32::from(u16_at(bytes, at + 2))
}

fn address_at(bytes: &[u8], at: usize) -> Address {
    Address([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}
