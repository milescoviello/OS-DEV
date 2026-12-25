use disk::{Disk, SECTOR, Sector};

use super::*;
use crate::log;
use crate::storage::check::{buffer, sum, write_and_restore};
use crate::text::Hex;

const LEAST_SECTORS: u64 = 8192;

struct ByDma(Drive);

impl Disk for ByDma {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        range(self.0, first, out.len())?;
        let _turn = TURN.lock();
        read_by_dma(self.0, first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        range(self.0, first, data.len())?;
        let _turn = TURN.lock();
        cache::forget(self.0.index() as u32, first, (data.len() / SECTOR) as u32);
        write_by_dma(self.0, first, data)
    }
}

fn read_sector_directly(drive: Drive, at: u64) -> Option<Sector> {
    let mut sector = [0; SECTOR];
    read_directly(drive, at, &mut sector)?;
    Some(sector)
}

fn compare_first_sectors(drive: Drive) -> bool {
    let mut are_equal = true;
    for at in 0..3 {
        let is_equal = match (ByDma(drive).sector(at), read_sector_directly(drive, at)) {
            (Some(by_dma), Some(by_port)) if by_dma == by_port => {
                let sum = sum(&by_dma);
                log!("[ata-dma] IDE DMA: sector {at} DMA==PIO OK (sum={sum:08x} first16={})", Hex(&by_dma[..16]));
                true
            }
            (Some(_), Some(_)) => {
                log!("[ata-dma] IDE DMA: sector {at} DMA!=PIO MISMATCH");
                false
            }
            _ => {
                log!("[ata-dma] sector {at}: read FAILED");
                false
            }
        };
        are_equal &= is_equal;
    }
    are_equal
}

fn compare_long_reads(drive: Drive, sectors: u64) -> Option<bool> {
    let (mut by_dma, mut by_port) = (buffer(MOST_AT_ONCE)?, buffer(MOST_AT_ONCE)?);
    let places = [64, sectors / 4, sectors / 2, sectors - 256];
    Some([1, 8, 9, 16, 64, MOST_AT_ONCE].into_iter().all(|count| {
        let (by_dma, by_port) = (&mut by_dma[..count * SECTOR], &mut by_port[..count * SECTOR]);
        places.into_iter().all(|at| {
            by_dma.fill(0xA5);
            let is_read = ByDma(drive).read(at, by_dma).is_some() && read_directly(drive, at, by_port).is_some();
            let is_equal = is_read && by_dma == by_port;
            if !is_equal {
                log!("[ata-dma] MISMATCH: drive {} lba {at}, {count} sectors (all read: {is_read})", drive.index());
            }
            is_equal
        })
    }))
}

pub fn compare_dma() {
    let drive = BOOT_DRIVE;
    let Some(bus_master) = bus_master() else {
        return log!("[ata-dma] IDE DMA unavailable (no PIIX3 bus-master IDE controller; PIO boot path intact).\n");
    };
    let Some(info) = info(drive) else {
        return log!("[ata-dma] IDE DMA unavailable (drive 0 absent; PIO boot path intact).\n");
    };
    let ports = bus_master.ports;
    log!("[ ok ] IDE bus-master DMA up: PIIX3 BMIDE found (BAR4 I/O base {ports:#x}, {MOST_AT_ONCE}-sector buffer)");
    let mut are_equal = compare_first_sectors(drive);
    for drive in [Drive::ALL[0], Drive::ALL[1]] {
        let Some(sectors) = super::info(drive).map(|info| info.sectors).filter(|&sectors| sectors >= LEAST_SECTORS)
        else {
            continue;
        };
        match compare_long_reads(drive, sectors) {
            Some(true) => {
                log!("[ ok ] IDE DMA: drive {}: reads of 1 to {MOST_AT_ONCE} sectors equal PIO", drive.index())
            }
            Some(false) => are_equal = false,
            None => log!("[ata-dma] no memory to compare long reads"),
        }
    }
    let last = info.sectors - 1;
    let is_written = write_and_restore(&ByDma(drive), last) == Some(true);
    let result = if is_written { "DMA==PIO OK (wrote+read back+restored)" } else { "MISMATCH" };
    log!("[ata-dma] IDE DMA write round-trip on sector {last}: {result}");
    if are_equal {
        log!("[ ok ] IDE DMA self-test complete (DMA path proven identical to PIO).\n");
    } else {
        log!("[ata-dma] IDE DMA self-test FAILED (see above).\n");
    }
}

pub fn write_past_128_gib() {
    let long = Drive::ALL.into_iter().skip(1).find_map(|drive| {
        let sectors = info(drive)?.sectors;
        (sectors > LAST_SHORT_SECTOR).then_some((drive, sectors))
    });
    let Some((drive, sectors)) = long else {
        return log!("[ata-lba48] no >128 GiB ATA disk attached (LBA48 path idle; LBA28 boot path intact).\n");
    };
    log!("[ ok ] ATA LBA48: drive {} is {sectors} sectors (> the 2^28 LBA28 limit)", drive.index());
    let at = (LAST_SHORT_SECTOR + 100_000).min(sectors - 1);
    let (mark, result) = match write_and_restore(&drive, at) {
        Some(true) => ("ok", "wrote + read back, data matches (LBA48 OK); original restored"),
        _ => ("!!", "MISMATCH/FAIL"),
    };
    log!("[ {mark} ] ATA LBA48 high-LBA round-trip at sector {at} (past the 128 GiB boundary): {result}\n");
}

pub fn use_cache() {
    let drive = BOOT_DRIVE;
    let Some(info) = info(drive) else {
        return log!("[ata-cache] drive 0 absent; self-test skipped.\n");
    };
    let last = info.sectors - 1;
    let Some(saved) = drive.sector(last) else {
        return log!("[ata-cache] could not read sector {last}; skipping\n");
    };
    let before = cache::hits_and_misses().0;
    let holds = |factor: usize| {
        let pattern: Sector = core::array::from_fn(|index| (index * factor + 1) as u8);
        drive.write(last, &pattern).is_some() && (0..2).all(|_| drive.sector(last) == Some(pattern))
    };
    let is_coherent = holds(7) && holds(13);
    drive.write(last, &saved);
    let (hits, misses) = cache::hits_and_misses();
    if is_coherent && hits > before {
        log!("[ ok ] ATA read cache: fill+hit+write-invalidate coherent ({hits} hits, {misses} misses).\n");
    } else {
        log!("[ata-cache] FAIL: coherent={is_coherent} hits+{}\n", hits - before);
    }
}

pub fn measure() {
    const SECTORS: usize = 64;
    let drive = Drive::ALL[1];
    let (Some(info), Some(mut out)) = (info(drive).filter(|info| info.sectors >= LEAST_SECTORS), buffer(SECTORS))
    else {
        return log!("[diskbench] drive 1 absent or tiny; skipped");
    };
    let first = info.sectors - 2048;
    let mut cycles_per_sector = |count: usize, read: &dyn Fn(u64, &mut [u8]) -> Option<()>| {
        let start = time_stamp();
        let is_read =
            out.chunks_mut(count * SECTOR).zip((first..).step_by(count)).all(|(part, at)| read(at, part).is_some());
        if is_read { (time_stamp() - start) / SECTORS as u64 } else { 0 }
    };
    for count in [1, 8] {
        let by_port = cycles_per_sector(count, &|at, out| read_directly(drive, at, out));
        let by_dma = cycles_per_sector(count, &|at, out| ByDma(drive).read(at, out));
        log!("[diskbench] {count}-sector reads, cycles per sector: PIO {by_port}, DMA {by_dma} (0 = failed)");
    }
}
