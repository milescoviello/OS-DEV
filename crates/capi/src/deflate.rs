use alloc::vec::Vec;
use core::ffi::c_int;

use codec::deflate::{Matcher, deflate};
use codec::gzip;

use crate::export;
use crate::memory::{length, slice, zeroed};

fn with_matcher(compress: impl FnOnce(&mut Matcher) -> Option<usize>) -> c_int {
    let mut matcher = Vec::new();
    if matcher.try_reserve_exact(1).is_err() {
        return -1;
    }
    matcher.push(Matcher::new());
    length(compress(&mut matcher[0]))
}

export! {
    unsafe fn raw_deflate(src: *const u8, len: c_int, out: *mut u8, outcap: c_int) -> c_int {
        let (data, out) = (slice(src, len.max(0) as usize), zeroed(out, outcap.max(0) as usize));
        with_matcher(|matcher| deflate(matcher, data, out))
    }
    unsafe fn gz_deflate(src: *const u8, len: c_int, out: *mut u8, outcap: c_int) -> c_int {
        let (data, out) = (slice(src, len.max(0) as usize), zeroed(out, outcap.max(0) as usize));
        with_matcher(|matcher| gzip::compress(matcher, data, out))
    }
}
