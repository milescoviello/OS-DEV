#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod code;
mod evaluate;
mod namespace;
mod tables;

pub use evaluate::{Machine, Method};
pub use namespace::{Kind, Name, Namespace, Object};
pub use tables::{ApicRecord, Fixed, Reset, Root, apic_records, hpet_address, sleep_values, table_addresses};
