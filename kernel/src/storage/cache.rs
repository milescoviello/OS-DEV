use core::ffi::{c_char, c_int, c_void};
use core::fmt::Write;
use core::sync::atomic::{AtomicI32, Ordering::Relaxed};

use capi::export;
use disk::cache::{Cache, Key};
use disk::{SECTOR, Sector};

use crate::bindings::ata_read_drive;
use crate::lock::Lock;
use crate::log;
use crate::memory::frames;
use crate::text::print_to;

const SMALLEST: usize = 128;
const SHARE_OF_FREE_MEMORY: u64 = 32;
const MOST_BYTES: u64 = 128 << 20;

static CACHE: Lock<Cache> = Lock::new(Cache::empty());

#[unsafe(export_name = "g_bcache_small")]
static STAYS_SMALL: AtomicI32 = AtomicI32::new(0);

fn sectors_for(bytes: u64) -> usize {
    let most = (bytes / Cache::BYTES_PER_SECTOR as u64) as usize;
    most.checked_ilog2().map_or(0, |bits| 1 << bits).max(SMALLEST)
}

fn start() {
    let free = frames::bytes_free();
    let wanted = match STAYS_SMALL.load(Relaxed) {
        0 => sectors_for((free / SHARE_OF_FREE_MEMORY).min(MOST_BYTES)),
        _ => SMALLEST,
    };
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

pub fn keep(owner: u32, first: u64, data: &[u8]) {
    for (sector, data) in (first..).zip(data.as_chunks::<SECTOR>().0) {
        CACHE.lock().put(Key { owner, sector }, data);
    }
}

pub fn forget(owner: u32, first: u64, count: u32) {
    CACHE.lock().forget(Key { owner, sector: first }, count);
}

pub fn forget_owner(owner: u32) {
    CACHE.lock().forget_where(|key| key.owner == owner);
}

pub fn forget_all() {
    CACHE.lock().forget_where(|_| true);
}

fn print(out: &mut impl Write) -> core::fmt::Result {
    let cache = CACHE.lock();
    let (sectors, used, twice, counts) = (cache.len(), cache.used(), cache.read_twice(), cache.counts());
    drop(cache);
    let (hits, misses, evicted) = (counts.hits, counts.misses, counts.evicted);
    writeln!(out, "entries {sectors} used {used} protected {twice} hits {hits} miss {misses} evicted {evicted}")
}

fn self_test() {
    const SECTORS: u32 = 2048;
    const LEAST_PERCENT: u64 = 90;
    let mut sector = [0; SECTOR];
    // SAFETY: the buffer has room for the one sector.
    let mut read_all = || (0..SECTORS).all(|at| unsafe { ata_read_drive(0, at, 1, sector.as_mut_ptr().cast()) } == 0);
    forget_all();
    if !read_all() {
        return log!("BCACHESELF: SKIP (no readable ata0)");
    }
    let before = CACHE.lock().counts();
    read_all();
    let after = CACHE.lock().counts();
    let (hits, misses) = (after.hits - before.hits, after.misses - before.misses);
    let percent = (hits * 100).checked_div(hits + misses).unwrap_or(0);
    let (sectors, span) = (CACHE.lock().len(), (SECTORS as usize * SECTOR) >> 10);
    let result = if percent >= LEAST_PERCENT { "PASSED" } else { "FAILED: the cache cannot hold 1 MiB" };
    log!(
        "BCACHESELF: {sectors} entries; re-reading a {span} KiB span hit {hits} of {} ({percent}%) -- {result}",
        hits + misses
    );
}

export! {
    fn bcache_init() { start() }
    fn bcache_selftest() { self_test() }
    fn bcache_flush() { forget_all() }
    fn bcache_inval_range(owner: u32, first: u64, count: u32) { forget(owner, first, count) }
}

export! {
    unsafe fn bcache_lookup(owner: u32, sector: u64, out: *mut c_void) -> c_int {
        CACHE.lock().get(Key { owner, sector }).map(|data| out.cast::<Sector>().write_unaligned(*data)).is_some().into()
    }
    unsafe fn bcache_install(owner: u32, sector: u64, data: *const c_void) {
        CACHE.lock().put(Key { owner, sector }, &data.cast::<Sector>().read_unaligned());
    }
    unsafe fn bcache_counts(hits: *mut u64, misses: *mut u64) {
        let counts = CACHE.lock().counts();
        hits.write(counts.hits);
        misses.write(counts.misses);
    }
    unsafe fn bcache_stats(out: *mut c_char, size: c_int) -> c_int { print_to(out, size, |out| print(out)) }
    unsafe fn blockdev_cache_format(out: *mut c_char, size: c_int) -> c_int { print_to(out, size, |out| print(out)) }
}
