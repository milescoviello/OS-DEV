use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_void};
use core::fmt::Write;

use capi::export;
use capi::memory::{array, slice};
use crypto::sha2::sha256;

use crate::lock::Lock;
use crate::text::print_to;

const MOST_BYTES: usize = 512 * 1024;
const MOST_BLOBS: usize = 512;

type Hash = [u8; 32];

/// Blobs are named by their hash, so storing the same bytes twice takes no more room.
struct Blobs {
    all: Vec<(Hash, Box<[u8]>)>,
    bytes: usize,
    repeats: u64,
}

static BLOBS: Lock<Blobs> = Lock::new(Blobs { all: Vec::new(), bytes: 0, repeats: 0 });

fn copy(data: &[u8]) -> Option<Box<[u8]>> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(data.len()).ok()?;
    copy.extend_from_slice(data);
    Some(copy.into_boxed_slice())
}

impl Blobs {
    fn store(&mut self, hash: Hash, data: &[u8]) -> Option<()> {
        if self.all.iter().any(|(known, _)| *known == hash) {
            self.repeats += 1;
            return Some(());
        }
        if self.all.len() == MOST_BLOBS || self.bytes + data.len() > MOST_BYTES {
            return None;
        }
        self.all.try_reserve(1).ok()?;
        self.all.push((hash, copy(data)?));
        self.bytes += data.len();
        Some(())
    }

    fn find(&self, hash: &Hash) -> Option<&[u8]> {
        self.all.iter().find(|(known, _)| known == hash).map(|(_, data)| &**data).filter(|data| sha256(data) == *hash)
    }
}

export! {
    unsafe fn cas_store(data: *const c_void, len: u32, out_hash: *mut u8) -> c_int {
        let data = slice(data.cast(), len as usize);
        let hash = sha256(data);
        out_hash.cast::<Hash>().write(hash);
        if BLOBS.lock().store(hash, data).is_some() { 0 } else { -1 }
    }
    unsafe fn cas_fetch(hash: *const u8, out: *mut c_void, room: u32) -> c_long {
        let blobs = BLOBS.lock();
        let Some(data) = blobs.find(array(hash)).filter(|data| data.len() <= room as usize) else { return -1 };
        out.cast::<u8>().copy_from_nonoverlapping(data.as_ptr(), data.len());
        data.len() as c_long
    }
    unsafe fn cas_format(out: *mut c_char, room: c_int) -> c_int {
        print_to(out, room, |out| {
            let blobs = BLOBS.lock();
            writeln!(out, "content-addressed store (blobs keyed by SHA-256)")?;
            writeln!(out, "Objects:\t{} / {MOST_BLOBS}\nBytes:\t{} / {MOST_BYTES}", blobs.all.len(), blobs.bytes)?;
            writeln!(out, "Dedup:\t{} store(s) deduplicated", blobs.repeats)
        })
    }
}
