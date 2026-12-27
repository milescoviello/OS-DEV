#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod bytes;
pub mod channels;
pub mod commands;
pub mod data;
pub mod firmware;
pub mod frames;
pub mod groups;
pub mod handshake;
pub mod joining;
pub mod messages;
pub mod modes;
pub mod networks;
pub mod pace;
pub mod received;
pub mod reordering;

pub type Address = [u8; 6];

fn word(bytes: &[u8]) -> Option<u32> {
    bytes.first_chunk().map(|bytes| u32::from_le_bytes(*bytes))
}

fn half(bytes: &[u8]) -> Option<u16> {
    bytes.first_chunk().map(|bytes| u16::from_le_bytes(*bytes))
}
