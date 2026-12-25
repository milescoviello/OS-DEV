mod bus_master;
mod drive;
mod tests;

use core::ffi::{CStr, c_char, c_int, c_uint, c_void};
use core::sync::atomic::{AtomicI32, AtomicU8, AtomicU64, Ordering::Relaxed};

use capi::export;
use disk::{Disk, SECTOR};

use super::{MOST_AT_ONCE, cache, sectors_at, status};
use crate::cpu::time_stamp;
use crate::lock::TaskLock;
use crate::once::Once;
use bus_master::{BusMaster, Direction, ended_short};
pub use drive::*;

const MOST_SECTORS: usize = 256;
const MOST_CACHED_AT_ONCE: usize = 256;
const LAST_SHORT_SECTOR: u64 = 1 << 28;
const RETRIES: usize = 3;

/// Both drives of a channel, and the CD-ROMs, share its registers.
pub static TURN: TaskLock<()> = TaskLock::new(());

#[unsafe(export_name = "g_ata_dma_reads")]
static READS_BY_DMA: AtomicI32 = AtomicI32::new(1);
#[unsafe(export_name = "g_ata_dma_writes")]
static WRITES_BY_DMA: AtomicI32 = AtomicI32::new(1);
#[unsafe(export_name = "g_ata_write_flush")]
static FLUSHES_WRITES: AtomicI32 = AtomicI32::new(1);

struct Commands {
    read: u8,
    write: u8,
    flush: u8,
}

const SHORT: Commands = Commands { read: 0x20, write: 0x30, flush: 0xE7 };
const LONG: Commands = Commands { read: 0x24, write: 0x34, flush: 0xEA };

#[derive(Clone, Copy)]
pub enum Failure {
    StaysBusy = 1,
    NoData = 2,
    Dma = 3,
}

struct Statistics {
    commands: AtomicU64,
    commands_by_dma: AtomicU64,
    sectors: AtomicU64,
    hits: AtomicU64,
    cycles: AtomicU64,
    hit_cycles: AtomicU64,
    retries: AtomicU64,
    failures: AtomicU64,
    last_failure: [AtomicU8; 3],
}

static STATISTICS: Statistics = Statistics {
    commands: AtomicU64::new(0),
    commands_by_dma: AtomicU64::new(0),
    sectors: AtomicU64::new(0),
    hits: AtomicU64::new(0),
    cycles: AtomicU64::new(0),
    hit_cycles: AtomicU64::new(0),
    retries: AtomicU64::new(0),
    failures: AtomicU64::new(0),
    last_failure: [const { AtomicU8::new(0) }; 3],
};

impl Statistics {
    fn keep_failure(&self, drive: Drive, failure: Failure) {
        let values = [failure as u8, drive.status(), drive.error()];
        self.last_failure.iter().zip(values).for_each(|(place, value)| place.store(value, Relaxed));
    }
}

pub struct Info {
    pub sectors: u64,
    pub has_long_addresses: bool,
    model: [u8; 40],
}

impl Info {
    const HAS_LONG_ADDRESSES: u16 = 1 << 10;
    const MODEL: core::ops::Range<usize> = 54..94;

    fn read(drive: Drive) -> Option<Self> {
        drive.identify()?;
        if drive.signature() != [0, 0] {
            return None;
        }
        drive.wait_for_data()?;
        let mut answer = [0; SECTOR];
        drive.data().read_into(&mut answer);
        let word = |index: usize| u16::from_le_bytes([answer[index * 2], answer[index * 2 + 1]]);
        let number =
            |words: core::ops::Range<usize>| words.rev().fold(0, |number, at| number << 16 | u64::from(word(at)));
        let has_long_addresses = word(83) & Self::HAS_LONG_ADDRESSES != 0;
        let long = Some(number(100..104)).filter(|&sectors| has_long_addresses && sectors != 0);
        let sectors = long.unwrap_or_else(|| number(60..62));
        let mut model = [0; 40];
        model.copy_from_slice(&answer[Self::MODEL]);
        model.as_chunks_mut::<2>().0.iter_mut().for_each(|word| word.reverse());
        (sectors != 0).then_some(Self { sectors, has_long_addresses, model })
    }

    pub fn model(&self) -> &[u8] {
        let len = self.model.iter().rposition(|&byte| byte != b' ' && byte != 0).map_or(0, |last| last + 1);
        &self.model[..len]
    }
}

pub fn info(drive: Drive) -> Option<&'static Info> {
    static DRIVES: Once<[Option<Info>; Drive::ALL.len()]> = Once::new();
    let find = || {
        let _turn = TURN.lock();
        Drive::ALL.map(Info::read)
    };
    DRIVES.get(find)[drive.index()].as_ref()
}

fn bus_master() -> Option<&'static BusMaster> {
    static BUS_MASTER: Once<Option<BusMaster>> = Once::new();
    BUS_MASTER.get(BusMaster::find).as_ref()
}

fn is_on(option: &AtomicI32) -> bool {
    option.load(Relaxed) != 0
}

fn range(drive: Drive, first: u64, len: usize) -> Option<core::ops::Range<u64>> {
    let end = first.checked_add((len / SECTOR) as u64)?;
    (len != 0 && end <= info(drive)?.sectors).then_some(first..end)
}

fn select_for(drive: Drive, first: u64, len: usize) -> Result<Commands, Failure> {
    let count = len / SECTOR;
    let is_long = first + count as u64 > LAST_SHORT_SECTOR;
    drive.wait_while_busy().ok_or(Failure::StaysBusy)?;
    drive.select_sectors(first, count, is_long);
    Ok(if is_long { LONG } else { SHORT })
}

fn read_by_port(drive: Drive, first: u64, out: &mut [u8]) -> Result<(), Failure> {
    drive.drain();
    for (part, first) in out.chunks_mut(MOST_SECTORS * SECTOR).zip((first..).step_by(MOST_SECTORS)) {
        drive.command(select_for(drive, first, part.len())?.read);
        for sector in part.as_chunks_mut::<SECTOR>().0 {
            drive.wait_for_data().ok_or(Failure::NoData)?;
            drive.data().read_into(sector);
        }
    }
    Ok(())
}

fn write_by_port(drive: Drive, first: u64, data: &[u8]) -> Result<(), Failure> {
    drive.drain();
    for (part, first) in data.chunks(MOST_SECTORS * SECTOR).zip((first..).step_by(MOST_SECTORS)) {
        let commands = select_for(drive, first, part.len())?;
        drive.command(commands.write);
        for sector in part.as_chunks::<SECTOR>().0 {
            drive.wait_for_data().ok_or(Failure::NoData)?;
            drive.data().write_from(sector);
        }
        flush(drive, commands.flush);
    }
    Ok(())
}

fn flush(drive: Drive, command: u8) {
    if is_on(&FLUSHES_WRITES) {
        drive.command(command);
        drive.wait_while_busy();
    }
}

fn by_dma(drive: Drive, first: u64, len: usize, direction: Direction) -> Option<&'static BusMaster> {
    let is_short = first + (len / SECTOR) as u64 <= LAST_SHORT_SECTOR;
    let bus_master = bus_master().filter(|_| is_short && len <= MOST_AT_ONCE * SECTOR)?;
    let result = bus_master.transfer(drive, first, len, direction);
    result.inspect_err(|&failure| STATISTICS.keep_failure(drive, failure)).ok()?;
    Some(bus_master)
}

fn read_by_dma(drive: Drive, first: u64, out: &mut [u8]) -> Option<()> {
    by_dma(drive, first, out.len(), Direction::Read)?.data.copy_to(0, out);
    Some(())
}

fn write_by_dma(drive: Drive, first: u64, data: &[u8]) -> Option<()> {
    if data.len() <= MOST_AT_ONCE * SECTOR {
        bus_master()?.data.copy_from(0, data);
    }
    by_dma(drive, first, data.len(), Direction::Write).map(|_| ())
}

fn read_from_drive(drive: Drive, first: u64, out: &mut [u8]) -> Option<()> {
    if is_on(&READS_BY_DMA) && read_by_dma(drive, first, out).is_some() {
        STATISTICS.commands_by_dma.fetch_add(1, Relaxed);
        return Some(());
    }
    for attempt in 0..=RETRIES {
        STATISTICS.retries.fetch_add(u64::from(attempt != 0), Relaxed);
        match read_by_port(drive, first, out) {
            Ok(()) => return Some(()),
            Err(failure) => STATISTICS.keep_failure(drive, failure),
        }
    }
    STATISTICS.failures.fetch_add(1, Relaxed);
    None
}

pub fn read(drive: Drive, first: u64, out: &mut [u8]) -> Option<()> {
    range(drive, first, out.len())?;
    let _turn = TURN.lock();
    let (start, owner) = (time_stamp(), drive.index() as u32);
    let known = cache::copy_known(owner, first, out);
    let rest = &mut out[known * SECTOR..];
    if rest.is_empty() {
        STATISTICS.hits.fetch_add(1, Relaxed);
        STATISTICS.hit_cycles.fetch_add(time_stamp() - start, Relaxed);
        return Some(());
    }
    let first = first + known as u64;
    let result = read_from_drive(drive, first, rest);
    if result.is_some() && rest.len() <= MOST_CACHED_AT_ONCE * SECTOR {
        cache::keep(owner, first, rest);
    }
    STATISTICS.commands.fetch_add(1, Relaxed);
    STATISTICS.sectors.fetch_add((rest.len() / SECTOR) as u64, Relaxed);
    STATISTICS.cycles.fetch_add(time_stamp() - start, Relaxed);
    result
}

pub fn read_directly(drive: Drive, first: u64, out: &mut [u8]) -> Option<()> {
    range(drive, first, out.len())?;
    let _turn = TURN.lock();
    read_by_port(drive, first, out).ok()
}

pub fn write(drive: Drive, first: u64, data: &[u8]) -> Option<()> {
    range(drive, first, data.len())?;
    let _turn = TURN.lock();
    cache::forget(drive.index() as u32, first, (data.len() / SECTOR) as u32);
    if is_on(&WRITES_BY_DMA) && write_by_dma(drive, first, data).is_some() {
        STATISTICS.commands_by_dma.fetch_add(1, Relaxed);
        flush(drive, SHORT.flush);
        return Some(());
    }
    write_by_port(drive, first, data).ok()
}

impl Disk for Drive {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        read(*self, first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        write(*self, first, data)
    }
}

const BOOT_DRIVE: Drive = Drive::ALL[0];

/// A count of 0 means 256, as in the drive's own register.
fn sector_count(count: u8) -> u32 {
    if count == 0 { MOST_SECTORS as u32 } else { count.into() }
}

fn last_failure(index: usize) -> u8 {
    STATISTICS.last_failure[index].load(Relaxed)
}

export! {
    fn ata_cache_flush() { cache::forget_all() }
    fn ata_dma_commands() -> u64 { STATISTICS.commands_by_dma.load(Relaxed) }
    fn ata_dma_short_count() -> u64 { ended_short() }
    fn ata_fail_stage_name() -> *const c_char {
        let name: &CStr = match last_failure(0) {
            1 => c"timed out waiting for BSY to clear",
            2 => c"timed out waiting for DRQ, or the drive set ERR",
            3 => c"the DMA transfer errored or timed out",
            _ => c"no recorded failure",
        };
        name.as_ptr()
    }
    fn ata_dma_selftest() { tests::compare_dma() }
    fn ata_lba48_selftest() { tests::write_past_128_gib() }
    fn ata_cache_selftest() { tests::use_cache() }
    fn ata_diskbench() { tests::measure() }
}

export! {
    unsafe fn ata_read(first: u32, count: u8, out: *mut c_void) -> c_int {
        status(sectors_at(out, sector_count(count)).and_then(|out| read(BOOT_DRIVE, first.into(), out)))
    }
    unsafe fn ata_write(first: u32, count: u8, data: *const c_void) -> c_int {
        let data = sectors_at(data.cast_mut(), sector_count(count));
        status(data.and_then(|data| write(BOOT_DRIVE, first.into(), data)))
    }
    unsafe fn ata_error_counts(retries: *mut u64, failures: *mut u64) {
        retries.write(STATISTICS.retries.load(Relaxed));
        failures.write(STATISTICS.failures.load(Relaxed));
    }
    unsafe fn ata_last_failure(stage: *mut c_uint, status: *mut c_uint, error: *mut c_uint) {
        [stage, status, error].into_iter().enumerate().for_each(|(index, out)| out.write(last_failure(index).into()));
    }
    unsafe fn ata_io_stats(
        commands: *mut u64, sectors: *mut u64, hits: *mut u64, cycles: *mut u64, hit_cycles: *mut u64,
    ) {
        let Statistics { commands: a, sectors: b, hits: c, cycles: d, hit_cycles: e, .. } = &STATISTICS;
        for (out, value) in [(commands, a), (sectors, b), (hits, c), (cycles, d), (hit_cycles, e)] {
            out.write(value.load(Relaxed));
        }
    }
}
