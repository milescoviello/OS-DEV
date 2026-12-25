#![cfg_attr(not(test), no_std)]

#[allow(dead_code, non_camel_case_types, non_snake_case, non_upper_case_globals)]
#[rustfmt::skip]
mod bindings;
pub mod calls;
pub mod canvas;
pub mod clipboard;
pub mod console;
pub mod files;
mod heap;
#[cfg(not(test))]
pub mod interrupt;
pub mod keys;
pub mod library;
pub mod lock;
pub mod memory;
pub mod network;
pub mod process;
pub mod program;
pub mod random;
pub mod ring;
#[cfg(not(test))]
pub mod runtime;
pub mod score;
#[cfg(not(test))]
pub mod signal;
pub mod sound;
pub mod system;
#[cfg(not(test))]
pub mod thread;
pub mod time;

extern crate alloc;

pub use canvas::Canvas;
pub use console::{Color, clear, set_color};
pub use keys::poll_key;
pub use random::Random;
pub use time::{sleep_ms, uptime_ms};
