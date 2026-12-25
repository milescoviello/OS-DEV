mod cache;
mod counters;
mod driver;
mod list;
mod mount;
mod raid;

use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering::*};

use capi::export;
use disk::{Disk, SECTOR};

use crate::bindings::{ata_dma_max_sectors, ata_read_drive_pio, blockdev_t};
use crate::lock::TaskLock;
use crate::log;
use crate::once::Once;
use counters::{Refusal, refuse};
use driver::Driver;

const MOST_DEVICES: usize = 8;
const MOST_CACHED_AT_ONCE: usize = 256;
const FIRST_OWN_CACHE_OWNER: u32 = 16;
const SMALLEST_UNSIZED: u64 = 2048;

#[repr(C)]
struct Shown {
    name: *const c_char,
    sectors: AtomicU64,
    reads: AtomicU64,
    sectors_read: AtomicU64,
    writes: AtomicU64,
    sectors_written: AtomicU64,
}

struct Device {
    shown: Shown,
    name: &'static CStr,
    driver: Driver,
    index: usize,
    turn: TaskLock<()>,
}

// SAFETY: the name is a constant, and the rest is atomic or behind a lock.
unsafe impl Send for Device {}
// SAFETY: as above.
unsafe impl Sync for Device {}

static DEVICES: [Once<Device>; MOST_DEVICES] = [const { Once::new() }; MOST_DEVICES];
static COUNT: AtomicUsize = AtomicUsize::new(0);
static REGISTERING: TaskLock<()> = TaskLock::new(());

fn devices() -> impl Iterator<Item = &'static Device> {
    DEVICES.iter().take(COUNT.load(Acquire)).filter_map(Once::done)
}

fn device(index: c_int) -> Option<&'static Device> {
    devices().nth(usize::try_from(index).ok()?)
}

fn register(name: &'static CStr, driver: Driver, sectors: u64) {
    let _turn = REGISTERING.lock();
    if let Some(known) = devices().find(|device| device.driver == driver) {
        known.shown.sectors.store(sectors, Relaxed);
        counters::REGISTERED_AGAIN.fetch_add(1, Relaxed);
        return;
    }
    let index = COUNT.load(Relaxed);
    let Some(place) = DEVICES.get(index) else { return };
    let zero = || AtomicU64::new(0);
    place.get(|| Device {
        shown: Shown {
            name: name.as_ptr(),
            sectors: AtomicU64::new(sectors),
            reads: zero(),
            sectors_read: zero(),
            writes: zero(),
            sectors_written: zero(),
        },
        name,
        driver,
        index,
        turn: TaskLock::new(()),
    });
    COUNT.store(index + 1, Release);
}

fn find_all() -> usize {
    counters::SEARCHES.fetch_add(1, Relaxed);
    driver::for_each_present(register);
    COUNT.load(Relaxed)
}

fn find_all_once() -> usize {
    match COUNT.load(Acquire) {
        0 => find_all(),
        count => count,
    }
}

impl Device {
    fn name(&self) -> &'static str {
        self.name.to_str().unwrap_or("?")
    }

    fn sectors(&self) -> u64 {
        self.shown.sectors.load(Relaxed)
    }

    /// The ATA driver keeps its sectors in the cache itself, under the number of the drive.
    fn cache_owner(&self) -> u32 {
        match self.driver {
            Driver::Ata(drive) => drive.into(),
            _ => FIRST_OWN_CACHE_OWNER + self.index as u32,
        }
    }

    fn has_own_cache(&self) -> bool {
        matches!(self.driver, Driver::Ata(_))
    }

    fn check(&self, first: u64, count: u64) -> Result<(), Refusal> {
        let sectors = self.sectors();
        match first.checked_add(count) {
            _ if sectors == 0 => Ok(()),
            _ if first >= sectors => Err(Refusal::StartsPastTheEnd),
            None => Err(Refusal::Overflows),
            Some(end) if end > sectors => Err(Refusal::EndsPastTheEnd),
            Some(_) => Ok(()),
        }
    }

    fn read_batch(&self, first: u64, out: &mut [u8]) -> Option<()> {
        let count = (out.len() / SECTOR) as u64;
        let refused = |why| refuse(why, self.index as c_int, first, count, self.sectors());
        self.check(first, count).map_err(refused).ok()?;
        self.driver.read(first, out).or_else(|| {
            refused(Refusal::DriverFailed);
            None
        })
    }

    fn read_in_batches(&self, first: u64, out: &mut [u8], mut done: impl FnMut(u64, &[u8])) -> Option<()> {
        // SAFETY: only reads a number.
        let most = unsafe { ata_dma_max_sectors() }.max(1) as usize;
        for (batch, first) in out.chunks_mut(most * SECTOR).zip((first..).step_by(most)) {
            self.read_batch(first, batch)?;
            done(first, batch);
        }
        Some(())
    }

    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        if self.has_own_cache() {
            self.read_in_batches(first, out, |_, _| {})?;
        } else {
            let _turn = self.turn.lock();
            let owner = self.cache_owner();
            let known = cache::copy_known(owner, first, out);
            let rest = &mut out[known * SECTOR..];
            self.read_in_batches(first + known as u64, rest, |first, batch| {
                if batch.len() <= MOST_CACHED_AT_ONCE * SECTOR {
                    cache::keep(owner, first, batch);
                }
            })?;
        }
        self.shown.reads.fetch_add(1, Relaxed);
        self.shown.sectors_read.fetch_add((out.len() / SECTOR) as u64, Relaxed);
        Some(())
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        let count = (data.len() / SECTOR) as u64;
        if self.check(first, count).is_err() {
            counters::refuse_write(first);
            return None;
        }
        counters::count_write(self.index, first, data);
        if self.has_own_cache() {
            self.driver.write(first, data)?;
        } else {
            let _turn = self.turn.lock();
            cache::forget(self.cache_owner(), first, count as u32);
            self.driver.write(first, data)?;
        }
        self.shown.writes.fetch_add(1, Relaxed);
        self.shown.sectors_written.fetch_add(count, Relaxed);
        Some(())
    }
}

impl Disk for &'static Device {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        Device::read(self, first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        Device::write(self, first, data)
    }
}

/// The disk that the system boots from is always on the ATA driver, so tests that write leave those alone.
fn scratch_devices() -> impl Iterator<Item = &'static Device> {
    devices().filter(|device| device.driver.can_write() && !matches!(device.driver, Driver::Ata(_)))
}

#[derive(Clone, Copy)]
pub struct ScratchDisk(&'static Device);

impl ScratchDisk {
    pub fn all() -> impl Iterator<Item = Self> {
        scratch_devices().map(Self)
    }

    pub fn name(self) -> &'static str {
        self.0.name()
    }

    pub fn sectors(self) -> Option<u64> {
        Some(self.0.sectors()).filter(|&sectors| sectors != 0)
    }

    pub fn read(self, first: u64, out: &mut [u8]) -> Option<()> {
        self.0.read(first, out)
    }

    pub fn write(self, first: u64, data: &[u8]) -> Option<()> {
        self.0.write(first, data)
    }
}

fn self_test() {
    let Some(device) = scratch_devices().next() else {
        return log!("  blockdev cache: no non-boot writable device; write self-test skipped");
    };
    let name = device.name();
    let last = device.sectors().checked_sub(1).unwrap_or(SMALLEST_UNSIZED);
    let Some(saved) = device.sector(last) else {
        return log!("  blockdev cache: self-test read failed on {name}");
    };
    let pattern = core::array::from_fn(|index| (index * 7 + 0x5A) as u8);
    let is_there = || device.sector(last) == Some(pattern);
    let mut works = device.write(last, &pattern).is_some() && is_there();
    cache::forget_all();
    works &= is_there();
    device.write(last, &saved);
    let result = if works { "OK" } else { "FAILED" };
    log!("  blockdev cache: write+read-back+coherence+durability on {name} lba {last}: {result}");
}

/// # Safety
/// `out` has room for `count` sectors.
unsafe fn sectors_at<'a>(out: *mut c_void, count: u32) -> Option<&'a mut [u8]> {
    if out.is_null() || count == 0 {
        return None;
    }
    // SAFETY: passed on to the caller.
    Some(unsafe { core::slice::from_raw_parts_mut(out.cast(), count as usize * SECTOR) })
}

fn status(result: Option<()>) -> c_int {
    if result.is_some() { 0 } else { -1 }
}

export! {
    fn blockdev_init() -> c_int { find_all() as c_int }
    fn blockdev_count() -> c_int { COUNT.load(Acquire) as c_int }
    fn blockdev_get(index: c_int) -> *mut blockdev_t {
        device(index).map_or(null_mut(), |device| (&raw const device.shown).cast_mut().cast())
    }
    fn blockdev_drop_cache(index: c_int, first: u64, count: u32) {
        if let Some(device) = device(index) {
            cache::forget(device.cache_owner(), first, count);
        }
    }
    fn blockdev_selftest() { self_test() }
}

export! {
    unsafe fn blockdev_read(index: c_int, first: u64, count: u32, out: *mut c_void) -> c_int {
        let (Some(device), Some(out)) = (device(index), sectors_at(out, count)) else {
            refuse(Refusal::BadRequest, index, first, count.into(), COUNT.load(Relaxed) as u64);
            return -1;
        };
        status(device.read(first, out))
    }
    unsafe fn blockdev_write(index: c_int, first: u64, count: u32, data: *const c_void) -> c_int {
        status(device(index).and_then(|device| device.write(first, sectors_at(data.cast_mut(), count)?)))
    }
    unsafe fn blockdev_read_raw(index: c_int, first: u64, count: u32, out: *mut c_void) -> c_int {
        let read = || {
            let (device, sectors) = (device(index)?, sectors_at(out, count)?);
            device.check(first, count.into()).ok()?;
            match device.driver {
                Driver::Ata(drive) => {
                    let result = ata_read_drive_pio(drive.into(), u32::try_from(first).ok()?, count, out);
                    (result >= 0).then_some(())
                }
                _ => device.read_batch(first, sectors),
            }
        };
        status(read())
    }
}
