#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod calculator;
mod cursor;
mod functions;
pub mod graph;
pub mod sheet;

pub use functions::Angles;
