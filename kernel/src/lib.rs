#![cfg_attr(not(test), no_std)]
#![cfg_attr(test, allow(dead_code, unused_imports, reason = "tests leave out what only runs on the machine itself"))]

extern crate alloc;
extern crate capi;

mod acpi;
mod audio;
#[allow(dead_code, non_camel_case_types, non_snake_case, non_upper_case_globals)]
#[rustfmt::skip]
mod bindings;
mod blobs;
mod bpf;
#[cfg(test)]
mod c_part;
mod call_ring;
mod cards;
mod compress;
mod console;
mod cookies;
mod cpu;
mod descriptors;
mod desktop;
mod disk_cipher;
mod display;
mod executable;
mod files;
mod futex;
mod input;
mod ipc;
mod linux_calls;
mod lock;
mod mappings;
mod measure;
mod memory;
mod memory_files;
mod module;
mod native_calls;
mod net;
mod once;
#[cfg(not(test))]
mod panic;
mod parallel;
mod pci;
mod port;
mod printf;
mod processes;
mod profile;
mod random;
mod render_node;
mod serial;
mod shared;
mod signals;
mod speaker;
mod storage;
mod symbols;
mod task;
mod text;
mod text_screen;
mod timer;
mod trace;
mod usb;
mod user;
mod user_files;
mod virtio;
mod wait;
mod wayland;
mod window;
