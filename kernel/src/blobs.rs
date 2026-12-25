use alloc::boxed::Box;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use crypto::sha2::sha256;

use crate::lock::Lock;

const MOST_BYTES: usize = 512 * 1024;
const MOST_BLOBS: usize = 512;

pub type Hash = [u8; 32];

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

pub fn print(out: &mut impl Write) -> fmt::Result {
    let blobs = BLOBS.lock();
    writeln!(out, "content-addressed store (blobs keyed by SHA-256)")?;
    writeln!(out, "Objects:\t{} / {MOST_BLOBS}\nBytes:\t{} / {MOST_BYTES}", blobs.all.len(), blobs.bytes)?;
    writeln!(out, "Dedup:\t{} store(s) deduplicated", blobs.repeats)
}

pub fn store(data: &[u8]) -> (Hash, bool) {
    let hash = sha256(data);
    (hash, BLOBS.lock().store(hash, data).is_some())
}

pub fn fetch(hash: &Hash, out: &mut [u8]) -> Option<usize> {
    let blobs = BLOBS.lock();
    let data = blobs.find(hash)?;
    out.get_mut(..data.len())?.copy_from_slice(data);
    Some(data.len())
}
