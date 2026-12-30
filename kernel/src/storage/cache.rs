use core::fmt::Write;

use disk::cache::{Cache, Key, Moment};
use disk::{SECTOR, Sector};

use crate::lock::Lock;
use crate::log;
use crate::memory::frames;

const SMALLEST: usize = 128;
const SHARE_OF_FREE_MEMORY: u64 = 16;
const MOST_BYTES: u64 = 1 << 30;
pub const MOST_AT_ONCE: usize = 256;

static CACHE: Lock<Cache> = Lock::new(Cache::empty());

fn sectors_for(bytes: u64) -> usize {
    let most = (bytes / Cache::BYTES_PER_SECTOR as u64) as usize;
    most.checked_ilog2().map_or(0, |bits| 1 << bits).max(SMALLEST)
}

pub fn start() {
    let free = frames::bytes_free();
    let wanted = sectors_for((free / SHARE_OF_FREE_MEMORY).min(MOST_BYTES));
    let Some(cache) = Cache::new(wanted).or_else(|| Cache::new(SMALLEST)) else {
        return log!("[bcache] no memory for {SMALLEST} sectors, so nothing is cached");
    };
    let sectors = cache.len();
    *CACHE.lock() = cache;
    log!("[bcache] {sectors} sectors ({} KiB) of {wanted} wanted, {} MiB free", (sectors * SECTOR) >> 10, free >> 20);
}

pub fn copy_known(owner: u32, first: u64, out: &mut [u8]) -> usize {
    let is_known =
        |(sector, out): (u64, &mut Sector)| CACHE.lock().get(Key { owner, sector }).map(|data| *out = *data).is_some();
    (first..).zip(out.as_chunks_mut::<SECTOR>().0).map(is_known).take_while(|&is_known| is_known).count()
}

/// `out` came from the disk, and what still waits for the disk is newer.
pub fn keep_read(owner: u32, first: u64, out: &mut [u8]) {
    for (sector, out) in (first..).zip(out.as_chunks_mut::<SECTOR>().0) {
        let (key, mut cache) = (Key { owner, sector }, CACHE.lock());
        match cache.waiting(key) {
            Some(newer) => *out = *newer,
            None => cache.put(key, out),
        }
    }
}

/// When there is no room for all of it, the part that was kept is still the newest content of its sectors.
pub fn keep_waiting(owner: u32, first: u64, data: &[u8]) -> bool {
    let mut sectors = (first..).zip(data.as_chunks::<SECTOR>().0);
    sectors.all(|(sector, data)| CACHE.lock().put_waiting(Key { owner, sector }, data))
}

pub fn take_waiting(owner: u32, until: Moment, out: &mut [Sector]) -> Option<(u64, usize)> {
    CACHE.lock().take_waiting(owner, until, out)
}

pub fn moment() -> Moment {
    CACHE.lock().moment()
}

pub fn is_almost_full() -> bool {
    CACHE.lock().is_almost_full()
}

fn keep(owner: u32, first: u64, data: &[u8]) {
    for (sector, data) in (first..).zip(data.as_chunks::<SECTOR>().0) {
        CACHE.lock().put(Key { owner, sector }, data);
    }
}

/// A file system reads its tables again right after it wrote them. A write that failed can have changed any part.
pub fn write_through(owner: u32, first: u64, data: &[u8], write: impl FnOnce() -> Option<()>) -> Option<()> {
    forget(owner, first, (data.len() / SECTOR) as u32);
    write()?;
    if data.len() <= MOST_AT_ONCE * SECTOR {
        keep(owner, first, data);
    }
    Some(())
}

pub fn forget(owner: u32, first: u64, count: u32) {
    CACHE.lock().forget(Key { owner, sector: first }, count);
}

pub fn forget_owner(owner: u32) {
    CACHE.lock().forget_where(|key| key.owner == owner);
}

pub fn hits_and_misses() -> (u64, u64) {
    let counts = CACHE.lock().counts();
    (counts.hits, counts.misses)
}

pub fn forget_all() {
    CACHE.lock().forget_where(|_| true);
}

pub fn print(out: &mut impl Write) -> core::fmt::Result {
    let cache = CACHE.lock();
    let (sectors, used, twice, counts) = (cache.len(), cache.used(), cache.read_twice(), cache.counts());
    drop(cache);
    let (hits, misses, evicted) = (counts.hits, counts.misses, counts.evicted);
    writeln!(out, "entries {sectors} used {used} protected {twice} hits {hits} miss {misses} evicted {evicted}")
}
