#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

pub mod aes;
pub mod chacha20poly1305;
#[rustfmt::skip]
mod curves;
pub mod der;
pub mod ecdsa;
pub mod gcm;
mod hash;
pub mod hkdf;
pub mod rsa;
pub mod sha1;
pub mod sha2;
#[rustfmt::skip]
mod tables;
mod uint;
pub mod x25519;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invalid;

fn same_tag(a: &[u8; 16], b: &[u8; 16]) -> bool {
    core::hint::black_box(a.iter().zip(b).fold(0, |difference, (x, y)| difference | (x ^ y))) == 0
}
