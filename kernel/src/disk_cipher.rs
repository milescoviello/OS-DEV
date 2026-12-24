use capi::export;
use capi::memory::{array, slice_mut};
use crypto::aes::{Aes128, BLOCK};

use crate::parallel::for_each_part;

/// Below 64 KiB, waking the other CPUs costs more than it saves.
const MIN_PARALLEL: usize = 4096 * BLOCK;

export! {
    unsafe fn aes128_ctr(data: *mut u8, len: usize, key: *const u8, nonce: *const u8) {
        let (data, aes, start) = (slice_mut(data, len), Aes128::new(array(key)), array(nonce));
        if data.len() > MIN_PARALLEL {
            for_each_part(data, BLOCK, |first, part| aes.apply_counter(part, start, first as u64));
        } else {
            aes.apply_counter(data, start, 0);
        }
    }
}
