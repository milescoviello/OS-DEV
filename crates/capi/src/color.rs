use core::ffi::{c_char, c_int};

use web::color::parse;

use crate::export;
use crate::memory::bytes;

const PARSED: u32 = 1 << 24;

export! {
    unsafe fn parse_color(v: *const c_char, vl: c_int) -> u32 {
        parse(bytes(v, vl)).map_or(0, |rgb| PARSED | rgb)
    }
}
