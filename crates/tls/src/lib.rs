#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod certificate;
mod handshake;
pub mod https;
mod message;
mod path;
mod record;
mod roots;

pub use handshake::{Peer, Text, Trust, connect};
pub use path::Problem;
pub use record::Session;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    HelloNotSent,
    NoServerHello,
    BadServerHello,
    Refused,
    OutOfMemory,
    Failed,
}

pub trait Transport {
    /// `None` when the other side closed the connection or stayed silent for too long.
    fn read(&mut self, out: &mut [u8]) -> Option<usize>;
    fn write(&mut self, data: &[u8]) -> Result<(), Error>;
    fn log(&mut self, line: core::fmt::Arguments);
}
