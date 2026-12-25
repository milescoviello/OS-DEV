use alloc::vec::Vec;

use disk::{Disk, SECTOR, Sector};

use super::MOST_AT_ONCE;
use crate::log;
use crate::text::Hex;

const LONG_READ_AT: u64 = 2048;

pub struct Printable<'a>(pub &'a [u8]);

impl core::fmt::Display for Printable<'_> {
    fn fmt(&self, out: &mut core::fmt::Formatter) -> core::fmt::Result {
        let shown = |byte: u8| if byte == b' ' || byte.is_ascii_graphic() { byte.into() } else { '.' };
        self.0.iter().try_for_each(|&byte| core::fmt::Write::write_char(out, shown(byte)))
    }
}

struct Spaced<'a>(&'a [u8]);

impl core::fmt::Display for Spaced<'_> {
    fn fmt(&self, out: &mut core::fmt::Formatter) -> core::fmt::Result {
        self.0.chunks(1).try_for_each(|byte| write!(out, "{} ", Hex(byte)))
    }
}

pub fn sum(bytes: &[u8]) -> u32 {
    bytes.iter().map(|&byte| u32::from(byte)).sum()
}

pub fn buffer(sectors: usize) -> Option<Vec<u8>> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(sectors * SECTOR).ok()?;
    buffer.resize(sectors * SECTOR, 0);
    Some(buffer)
}

pub fn show_sectors(name: &str, disk: &impl Disk) {
    for at in 0..3 {
        match disk.sector(at) {
            None => log!("[{name}] sector {at}: READ FAILED"),
            Some(sector) => {
                let (sum, first) = (sum(&sector), &sector[..16]);
                log!("[{name}] sector {at} sum={sum:08x} first16={} |{}|", Spaced(first), Printable(first));
            }
        }
    }
}

/// A long read uses more than one page of the buffer, which a short one never does.
pub fn compare_long_read(name: &str, disk: &impl Disk, sectors: u64) {
    if sectors < LONG_READ_AT + MOST_AT_ONCE as u64 {
        return;
    }
    let (Some(mut long), Some(mut single)) = (buffer(MOST_AT_ONCE), buffer(MOST_AT_ONCE)) else {
        return log!("[{name}] no memory to compare a long read");
    };
    let is_read = disk.read(LONG_READ_AT, &mut long).is_some()
        && single.chunks_mut(SECTOR).zip(LONG_READ_AT..).all(|(sector, at)| disk.read(at, sector).is_some());
    let difference = long.iter().zip(&single).position(|(a, b)| a != b);
    match (is_read, difference) {
        (true, None) => log!("[ ok ] {name}: a {MOST_AT_ONCE}-sector read is byte-identical to single-sector reads"),
        (true, Some(at)) => {
            log!("[FAIL] {name}: a {MOST_AT_ONCE}-sector read differs from single-sector reads at byte {at}")
        }
        (false, _) => log!("[FAIL] {name}: a {MOST_AT_ONCE}-sector read at {LONG_READ_AT} failed"),
    }
}

/// Writes a pattern, reads it back and puts the old content back.
pub fn write_and_restore(disk: &impl Disk, at: u64) -> Option<bool> {
    let saved = disk.sector(at)?;
    let pattern: Sector = core::array::from_fn(|index| 0xA5 ^ index as u8);
    let is_written = disk.write(at, &pattern).is_some() && disk.sector(at) == Some(pattern);
    let is_restored = disk.write(at, &saved).is_some() && disk.sector(at) == Some(saved);
    Some(is_written && is_restored)
}

pub fn check_write(name: &str, disk: &impl Disk, sectors: u64) {
    let Some(last) = sectors.checked_sub(1) else { return };
    let result = match write_and_restore(disk, last) {
        Some(true) => "OK (wrote+read back+restored)",
        Some(false) => "MISMATCH",
        None => return,
    };
    log!("[{name}] write round-trip on sector {last}: {result}");
}
