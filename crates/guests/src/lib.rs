#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

extern crate alloc;

pub mod arithmetic;
pub mod controls;
pub mod decode;
pub mod emulate;
pub mod features;
pub mod io_apic;
pub mod local_apic;
pub mod messages;
pub mod paging;
pub mod pic;
pub mod pit;
pub mod segments;
