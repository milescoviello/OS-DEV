#![cfg_attr(not(test), no_std)]
#![cfg_attr(test, allow(dead_code, unused_imports, reason = "tests leave out what only runs on the machine itself"))]

extern crate alloc;
extern crate capi;

mod acpi;
#[allow(dead_code, non_camel_case_types, non_snake_case, non_upper_case_globals)]
mod bindings;
mod compress;
mod console;
mod cookies;
mod cpu;
mod disk_cipher;
mod ipc;
mod lock;
mod memory;
mod once;
#[cfg(not(test))]
mod panic;
mod parallel;
mod pci;
mod port;
mod printf;
mod profile;
mod serial;
mod speaker;
mod string;
mod symbols;
mod task;
mod text;
mod text_screen;
mod timer;
mod user;
mod wait;
