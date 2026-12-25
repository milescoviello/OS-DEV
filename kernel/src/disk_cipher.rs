use crypto::aes::{Aes128, BLOCK};

use crate::parallel::for_each_part;

/// Below 64 KiB, waking the other CPUs costs more than it saves.
const MIN_PARALLEL: usize = 4096 * BLOCK;

pub fn apply(data: &mut [u8], key: &[u8; 16], start: &[u8; 16]) {
    let aes = Aes128::new(key);
    if data.len() > MIN_PARALLEL {
        for_each_part(data, BLOCK, |first, part| aes.apply_counter(part, start, first as u64));
    } else {
        aes.apply_counter(data, start, 0);
    }
}
