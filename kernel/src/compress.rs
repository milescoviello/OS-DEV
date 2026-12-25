use codec::deflate::{Matcher, deflate};

use crate::lock::Lock;

/// Always ready, because the swapper compresses pages when no memory is left.
static MATCHER: Lock<Matcher> = Lock::new(Matcher::new());

pub fn pack(input: &[u8], out: &mut [u8]) -> Option<usize> {
    deflate(&mut MATCHER.lock(), input, out)
}

pub fn png(rgb: &[u8], width: usize, out: &mut [u8]) -> Option<usize> {
    image::png::encode(&mut MATCHER.lock(), rgb, width, out)
}
