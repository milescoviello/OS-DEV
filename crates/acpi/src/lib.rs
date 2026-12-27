#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod code;
mod machine;
mod namespace;
mod tables;

pub use machine::{Data, Error, Host, Result, Space, State};
pub use namespace::{Kind, Name, Namespace, Object};
pub use tables::{ApicRecord, Fixed, Reset, Root, apic_records, hpet_address, sleep_values, table_addresses};
