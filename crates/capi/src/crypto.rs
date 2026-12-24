use crypto::{chacha20poly1305, sha1::sha1, sha2};

use crate::export;
use crate::memory::{array, slice, zeroed};

export! {
    unsafe fn sha1_hash(data: *const u8, len: usize, out: *mut u8) {
        out.cast::<[u8; 20]>().write(sha1(slice(data, len)))
    }
    unsafe fn sha256(data: *const u8, len: usize, out: *mut u8) {
        out.cast::<[u8; 32]>().write(sha2::sha256(slice(data, len)))
    }
    unsafe fn sha512(data: *const u8, len: usize, out: *mut u8) {
        out.cast::<[u8; 64]>().write(sha2::sha512(slice(data, len)))
    }
    unsafe fn chacha20_keystream(out: *mut u8, len: usize, key: *const u8, counter: u32, nonce: *const u8) {
        chacha20poly1305::keystream(zeroed(out, len), array(key), counter, array(nonce))
    }
}
