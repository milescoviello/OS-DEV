#![no_std]

#[allow(dead_code, non_camel_case_types, non_snake_case, non_upper_case_globals)]
#[rustfmt::skip]
mod bindings;
pub mod calls;
pub mod canvas;
mod heap;
mod runtime;
mod start;

extern crate alloc;

use core::fmt::{self, Write};

pub use canvas::Canvas;

pub const ESCAPE: u8 = 27;

pub fn uptime_ms() -> u64 {
    // SAFETY: takes no arguments and only reads the clock.
    unsafe { bindings::sys_uptime_ms() }
}

pub fn sleep_ms(ms: u16) {
    // SAFETY: takes a plain number.
    unsafe { bindings::sys_sleep(ms.into()) }
}

pub fn poll_key() -> Option<u8> {
    // SAFETY: takes no arguments.
    u8::try_from(unsafe { bindings::sys_pollkey() }).ok().filter(|&key| key != 0)
}

pub struct Output;

impl Write for Output {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for chunk in text.as_bytes().chunks(127) {
            let mut line = [0u8; 128];
            line[..chunk.len()].copy_from_slice(chunk);
            // SAFETY: `line` ends in a zero byte, because a chunk is at most 127 bytes.
            unsafe { bindings::print(line.as_ptr().cast()) }
        }
        Ok(())
    }
}

#[macro_export]
macro_rules! println {
    ($($arg:tt)*) => {{
        use core::fmt::Write;
        let _ = writeln!($crate::Output, $($arg)*);
    }};
}
