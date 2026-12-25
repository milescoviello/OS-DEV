//! The program and this process share one address space, so its pointers are used as they are.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const CODE: u64 = 0x4000_0000;
pub const HEAP: u64 = 0x5000_0000;
pub const HEAP_BYTES: u64 = 0x1000_0000;
pub const MAPPED: u64 = 0x6000_0000;
pub const MAPPED_BYTES: u64 = 0x1000_0000;

static HEAP_END: AtomicU64 = AtomicU64::new(HEAP);
static MAPPED_END: AtomicU64 = AtomicU64::new(MAPPED);

fn slice(address: u64, len: usize) -> &'static [u8] {
    // SAFETY: a wrong pointer from the program faults, which ends the session as a crash.
    unsafe { core::slice::from_raw_parts(core::ptr::with_exposed_provenance(address as usize), len) }
}

pub fn holds(address: u64, bytes: &[u8]) -> bool {
    (CODE..HEAP).contains(&address) && slice(address, bytes.len()) == bytes
}

pub fn read(address: u64, len: usize) -> Vec<u8> {
    slice(address, len).to_vec()
}

pub fn read_words(address: u64, count: usize) -> Vec<u32> {
    slice(address, count * 4).as_chunks().0.iter().map(|bytes| u32::from_le_bytes(*bytes)).collect()
}

pub fn read_text(address: u64) -> String {
    let len = (0..).position(|offset| slice(address + offset, 1) == [0]).expect("an end of the text");
    String::from_utf8_lossy(slice(address, len)).into_owned()
}

pub fn write(address: u64, bytes: &[u8]) {
    let target = core::ptr::with_exposed_provenance_mut::<u8>(address as usize);
    // SAFETY: as in `slice`. The program does not run while its call is answered.
    unsafe { target.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
}

pub fn grow_heap(bytes: i64) -> i64 {
    let end = HEAP_END.load(Relaxed);
    let new = end.saturating_add_signed(bytes);
    if !(HEAP..=HEAP + HEAP_BYTES).contains(&new) {
        return -1;
    }
    HEAP_END.store(new, Relaxed);
    end as i64
}

pub fn map(bytes: u64) -> i64 {
    let bytes = bytes.next_multiple_of(4096);
    let start = MAPPED_END.fetch_add(bytes, Relaxed);
    if start + bytes > MAPPED + MAPPED_BYTES { 0 } else { start as i64 }
}
