#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

extern crate alloc;

pub mod commands;
pub mod places;
pub mod registers;
pub mod tables;
