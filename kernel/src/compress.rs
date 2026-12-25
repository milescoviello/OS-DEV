use core::ffi::c_int;

use capi::export;
use capi::memory::{length, slice, zeroed};
use codec::deflate::{Matcher, deflate};
use codec::gzip;

use crate::lock::Lock;

/// Always ready, because the swapper compresses pages when no memory is left.
static MATCHER: Lock<Matcher> = Lock::new(Matcher::new());

pub fn pack(input: &[u8], out: &mut [u8]) -> Option<usize> {
    deflate(&mut MATCHER.lock(), input, out)
}

pub fn png(rgb: &[u8], width: usize, out: &mut [u8]) -> Option<usize> {
    image::png::encode(&mut MATCHER.lock(), rgb, width, out)
}

export! {
    unsafe fn gz_deflate(src: *const u8, len: c_int, out: *mut u8, outcap: c_int) -> c_int {
        length(gzip::compress(&mut MATCHER.lock(), slice(src, len.max(0) as usize), zeroed(out, outcap.max(0) as usize)))
    }
}
