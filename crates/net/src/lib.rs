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

const LOOPBACK_6: [u8; 16] = 1u128.to_be_bytes();

impl Address {
    pub const NONE: Self = Self([0; 4]);
    pub const THIS_COMPUTER: Self = Self([127, 0, 0, 1]);
    pub const EVERYONE: Self = Self([255; 4]);

    /// No machine has an address in 0.0.0.0/8, so the few of IPv6 that mean this computer have their places there.
    pub const THIS_COMPUTER_6: Self = Self([0, 0, 0, 1]);
    pub const ANY_OF_6: Self = Self([0, 0, 0, 2]);
    pub const ANY_OF_BOTH: Self = Self([0, 0, 0, 3]);

    pub fn is_of_6(self) -> bool {
        matches!(self, Self::THIS_COMPUTER_6 | Self::ANY_OF_6 | Self::ANY_OF_BOTH)
    }

    pub fn is_any(self) -> bool {
        matches!(self, Self::NONE | Self::ANY_OF_6 | Self::ANY_OF_BOTH)
    }

    pub fn takes_in(self, to: Self) -> bool {
        let is_only_of_6 = matches!(to, Self::THIS_COMPUTER_6 | Self::ANY_OF_6);
        match self {
            Self::ANY_OF_BOTH => true,
            Self::ANY_OF_6 => is_only_of_6,
            Self::NONE => !is_only_of_6,
            _ => self == to,
        }
    }

    /// To Linux, what is sent to no address at all is for this computer.
    pub fn as_destination(self) -> Self {
        match self {
            Self::NONE => Self::THIS_COMPUTER,
            Self::ANY_OF_6 | Self::ANY_OF_BOTH => Self::THIS_COMPUTER_6,
            _ => self,
        }
    }

    pub fn to_6(self) -> [u8; 16] {
        match self {
            Self::ANY_OF_6 | Self::ANY_OF_BOTH => [0; 16],
            Self::THIS_COMPUTER_6 => LOOPBACK_6,
            Self([a, b, c, d]) => [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, a, b, c, d],
        }
    }

    pub fn from_6(address: [u8; 16]) -> Option<Self> {
        match address {
            LOOPBACK_6 => Some(Self::THIS_COMPUTER_6),
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, a, b, c, d] => {
                Some(Self([a, b, c, d])).filter(|address| !address.is_of_6())
            }
            address => (address == [0; 16]).then_some(Self::ANY_OF_BOTH),
        }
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
        self.0[0] == 127 || self == Self::THIS_COMPUTER_6
    }

    pub fn is_group(self) -> bool {
        self.0[0] & 0xF0 == 224
    }

    pub fn is_in_the_net_of(self, other: Self, mask: Self) -> bool {
        self.0.iter().zip(other.0).zip(mask.0).all(|((a, b), mask)| a & mask == b & mask)
    }
}

impl fmt::Display for Address {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        let [a, b, c, d] = self.0;
        match *self {
            Self::THIS_COMPUTER_6 => write!(out, "::1"),
            Self::ANY_OF_6 | Self::ANY_OF_BOTH => write!(out, "::"),
            _ => write!(out, "{a}.{b}.{c}.{d}"),
        }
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
