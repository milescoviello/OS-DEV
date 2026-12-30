pub mod ahci;
pub mod ata;
pub mod blocks;
pub mod boot_volume;
pub mod cache;
pub mod cd;
pub mod check;
mod driver;
pub mod floppy;
pub mod known_names;
pub mod list;
pub mod loops;
pub mod memory;
pub mod mount;
pub mod names;
pub mod nvme;
pub mod raid;
pub mod readers;
pub mod removable;
pub mod sdhci;

use core::ffi::{CStr, c_char};
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};

use disk::cache::Moment;
use disk::{Disk, SECTOR, Sector};

use crate::lock::{TaskLock, with_interrupts};
use crate::log;
use crate::once::Once;
use crate::task;
use driver::Driver;

const AROUND: usize = 32;
const MOST_DEVICES: usize = 20;
/// As much as one DMA buffer of a driver holds.
pub const MOST_AT_ONCE: usize = 256;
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
    has_lost_writes: AtomicBool,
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

fn register(name: &'static CStr, driver: Driver, sectors: u64) {
    let _turn = REGISTERING.lock();
    if let Some(known) = devices().find(|device| device.driver == driver) {
        known.shown.sectors.store(sectors, Relaxed);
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
        has_lost_writes: AtomicBool::new(false),
    });
    COUNT.store(index + 1, Release);
}

fn set_sectors(driver: Driver, sectors: u64) {
    if let Some(device) = devices().find(|device| device.driver == driver) {
        device.shown.sectors.store(sectors, Relaxed);
        let all = 0..u64::MAX;
        if !mount::is_any_in_use(device.index, &all) {
            mount::let_go(device.index, &all);
        }
    }
}

fn find_all() -> usize {
    driver::for_each_present(register);
    COUNT.load(Relaxed)
}

pub fn find_new() {
    let before = COUNT.load(Acquire);
    if mount::is_scanned() && find_all() > before {
        mount::mount_from(before);
    }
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
            Driver::Ata(drive) => drive.index() as u32,
            _ => FIRST_OWN_CACHE_OWNER + self.index as u32,
        }
    }

    /// Of an image, the volume with its file keeps the sectors.
    fn has_own_cache(&self) -> bool {
        matches!(self.driver, Driver::Ata(_) | Driver::Loop(_))
    }

    fn has(&self, first: u64, count: u64) -> bool {
        let sectors = self.sectors();
        sectors == 0 || first < sectors && first.checked_add(count).is_some_and(|end| end <= sectors)
    }

    fn read_batch(&self, first: u64, out: &mut [u8]) -> Option<()> {
        self.has(first, (out.len() / SECTOR) as u64).then_some(())?;
        self.driver.read(first, out)
    }

    fn read_in_batches(&self, first: u64, out: &mut [u8], mut done: impl FnMut(u64, &mut [u8])) -> Option<()> {
        for (batch, first) in out.chunks_mut(MOST_AT_ONCE * SECTOR).zip((first..).step_by(MOST_AT_ONCE)) {
            self.read_batch(first, batch)?;
            done(first, batch);
        }
        Some(())
    }

    /// A USB stick needs 380 us for all of these and 260 us for a quarter, and who reads a table goes on to its neighbours.
    fn read_with_neighbours(&self, first: u64, out: &mut [u8]) -> Option<()> {
        static ROOM: TaskLock<[Sector; 2 * AROUND]> = TaskLock::new([[0; SECTOR]; 2 * AROUND]);
        let end = first.checked_add((out.len() / SECTOR) as u64)?.checked_next_multiple_of(AROUND as u64)?;
        let start = first - first % AROUND as u64;
        let mut room = ROOM.lock();
        let room = room.get_mut(..(end - start) as usize)?.as_flattened_mut();
        self.read_batch(start, room)?;
        cache::keep_read(self.cache_owner(), start, room);
        out.copy_from_slice(room[(first - start) as usize * SECTOR..].get(..out.len())?);
        Some(())
    }

    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        if self.has_own_cache() {
            self.read_in_batches(first, out, |_, _| {})?;
        } else if cache::copy_known(self.cache_owner(), first, out) * SECTOR < out.len() {
            let _turn = self.turn.lock();
            let owner = self.cache_owner();
            let known = cache::copy_known(owner, first, out);
            let (first, rest) = (first + known as u64, &mut out[known * SECTOR..]);
            // Whoever had the turn before can have brought all of it.
            let has_neighbours = !rest.is_empty() && rest.len() < AROUND * SECTOR;
            if !has_neighbours || self.read_with_neighbours(first, rest).is_none() {
                self.read_in_batches(first, rest, |first, batch| cache::keep_read(owner, first, batch))?;
            }
        }
        self.shown.reads.fetch_add(1, Relaxed);
        self.shown.sectors_read.fetch_add((out.len() / SECTOR) as u64, Relaxed);
        Some(())
    }

    fn read_directly(&self, first: u64, out: &mut [u8]) -> Option<()> {
        self.write_waiting();
        let count = (out.len() / SECTOR) as u64;
        cache::forget(self.cache_owner(), first, count as u32);
        self.has(first, count).then_some(())?;
        match self.driver {
            Driver::Ata(drive) => ata::read_directly(drive, first, out),
            _ => self.read_batch(first, out),
        }
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        let count = (data.len() / SECTOR) as u64;
        self.has(first, count).then_some(())?;
        if self.has_own_cache() {
            self.driver.write(first, data)?;
        } else {
            let _turn = self.turn.lock();
            for (batch, first) in data.chunks(MOST_AT_ONCE * SECTOR).zip((first..).step_by(MOST_AT_ONCE)) {
                cache::write_through(self.cache_owner(), first, batch, || self.driver.write(first, batch))?;
            }
        }
        self.count_write(count);
        Some(())
    }

    fn count_write(&self, sectors: u64) {
        self.shown.writes.fetch_add(1, Relaxed);
        self.shown.sectors_written.fetch_add(sectors, Relaxed);
    }

    fn write_later(&self, first: u64, data: &[u8]) -> Option<()> {
        let count = (data.len() / SECTOR) as u64;
        self.has(first, count).then_some(())?;
        if matches!(self.driver, Driver::Loop(_)) {
            return self.write(first, data);
        }
        while !cache::keep_waiting(self.cache_owner(), first, data) {
            if !self.write_some(cache::moment()) {
                return self.write(first, data);
            }
        }
        self.count_write(count);
        Some(())
    }

    fn write_taken<'a>(&self, take: impl FnOnce() -> Option<(u64, &'a [u8])>) -> Option<Option<()>> {
        if let Driver::Ata(drive) = self.driver {
            return ata::write_taken(drive, take);
        }
        let turn = self.turn.lock();
        let written = take().map(|(first, data)| self.driver.write(first, data));
        turn.hand_over();
        written
    }

    fn write_some(&self, until: Moment) -> bool {
        static ROOM: TaskLock<[Sector; MOST_AT_ONCE]> = TaskLock::new([[0; SECTOR]; MOST_AT_ONCE]);
        let mut room = ROOM.lock();
        let mut taken = (0, 0);
        let written = self.write_taken(|| {
            taken = cache::take_waiting(self.cache_owner(), until, &mut *room)?;
            Some((taken.0, room[..taken.1].as_flattened()))
        });
        if written == Some(None) {
            let (first, count) = taken;
            log!("[storage] {}: {count} sectors at {first} could not be written and are lost", self.name());
            cache::forget(self.cache_owner(), first, count as u32);
            self.has_lost_writes.store(true, Relaxed);
        }
        written.is_some()
    }

    fn write_waiting(&self) {
        let now = cache::moment();
        while self.write_some(now) {}
    }

    /// Whoever writes much waits here for the disk, while nobody waits for a lock of theirs yet.
    fn make_room(&self, bytes: usize) {
        let batches = 1 + bytes / (MOST_AT_ONCE * SECTOR);
        _ = (0..batches).all(|_| cache::is_almost_full() && self.write_some(cache::moment()));
    }

    /// Programs learn of a write that failed in the background from the next flush, as on Linux.
    fn flush(&self) -> Option<()> {
        if let Driver::Loop(number) = self.driver {
            return loops::flush(number);
        }
        self.write_waiting();
        (!self.has_lost_writes.swap(false, Relaxed)).then_some(())
    }
}

/// The caller holds no `Lock`.
pub fn flush_all() -> bool {
    with_interrupts(|| devices().filter(|device| device.flush().is_none()).count() == 0)
}

/// A program that writes on after the last flush leaves half of a change on the disk, so none can as long as the result
/// lives.
pub fn stop() -> impl Sized {
    flush_all();
    let changes_stopped = (mount::AllLeft::new(), boot_volume::stop_changes());
    flush_all();
    changes_stopped
}

pub fn drop_caches(drops_content: bool, drops_names: bool) {
    if drops_content {
        flush_all();
        crate::files::shared_pages::make_room(|| false);
        cache::forget_all();
    }
    if drops_names {
        known_names::forget_all();
    }
}

pub fn flush_regularly() {
    const EVERY_MS: u64 = 1000;
    loop {
        task::sleep_ms(EVERY_MS);
        crate::files::open_path::delete_unused();
        crate::files::shared_pages::make_room_regularly();
        devices().for_each(Device::write_waiting);
    }
}

impl Disk for &'static Device {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        Device::read(self, first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        Device::write(self, first, data)
    }

    fn write_later(&self, first: u64, data: &[u8]) -> Option<()> {
        Device::write_later(self, first, data)
    }

    fn flush(&self) -> Option<()> {
        Device::flush(self)
    }

    fn make_room(&self, bytes: usize) {
        Device::make_room(self, bytes);
    }

    fn read_again(&self, first: u64, out: &mut [u8]) -> Option<()> {
        self.read_directly(first, out)
    }
}

pub fn uses() -> impl Iterator<Item = (&'static str, [u64; 4])> {
    devices().map(|device| {
        let Shown { reads, sectors_read, writes, sectors_written, .. } = &device.shown;
        (device.name(), [reads, sectors_read, writes, sectors_written].map(|count| count.load(Relaxed)))
    })
}

/// The disk that the system boots from is on the ATA driver or in memory, so tests that write leave those alone.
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

pub fn self_test() {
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
    flush_all();
    cache::forget_all();
    works &= is_there();
    device.write(last, &saved);
    let result = if works { "OK" } else { "FAILED" };
    log!("  blockdev cache: write+read-back+coherence+durability on {name} lba {last}: {result}");
}
