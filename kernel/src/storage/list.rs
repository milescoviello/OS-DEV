use core::ffi::{c_char, c_int};
use core::fmt::{self, Write};

use capi::export;
use disk::fat::Volume;
use disk::partition::{self, Partition, Scheme};
use disk::{Disk, SECTOR, has_boot_signature};

use super::{Device, ata, devices, find_all_once, mount};
use crate::log;
use crate::text::print_to;

const MOST_STARTS: usize = 16;
const MOST_LISTED: usize = 32;
const SECTORS_PER_MIB: u64 = 2048;
const BYTES_PER_SECTOR_AT: usize = 11;
const FAT32_NAME_AT: usize = 82;
const FAT32_NAME: &[u8] = b"FAT32";
const LEAST_LBA48_SECTOR: u64 = 1 << 28;

/// Where a volume can start: at each partition, or at the first sector of a disk without a partition table.
pub(super) fn volume_starts(device: &'static Device) -> impl Iterator<Item = u64> {
    let mut starts = [None; MOST_STARTS];
    let first = device.sector(0).unwrap_or([0; SECTOR]);
    let is_one_volume = has_boot_signature(&first)
        && first[BYTES_PER_SECTOR_AT..].starts_with(&(SECTOR as u16).to_le_bytes())
        && first[FAT32_NAME_AT..].starts_with(FAT32_NAME);
    if is_one_volume {
        starts[0] = Some(0);
    } else {
        let sectors = device.sectors();
        let table = partition::scan(&device, |partition| sectors == 0 || partition.start < sectors);
        starts.iter_mut().zip(table.partitions()).for_each(|(start, partition)| *start = Some(partition.start));
    }
    starts.into_iter().flatten()
}

fn print_entry(out: &mut impl Write, name: impl fmt::Display, size: Option<u64>) -> fmt::Result {
    match size {
        None => writeln!(out, "{name}/  (dir)"),
        Some(size) => writeln!(out, "{name}  ({size} bytes)"),
    }
}

struct Log;

impl Write for Log {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        crate::console::print(format_args!("{text}"));
        Ok(())
    }
}

fn fat_volumes(device: &'static Device) -> impl Iterator<Item = (u64, Volume<&'static Device>)> {
    volume_starts(device).filter_map(move |start| Some((start, Volume::open(device, start)?)))
}

fn show_entries(volume: &Volume<&'static Device>, mut show: impl FnMut(&[u8], Option<u64>)) -> usize {
    let mut count = 0;
    volume.list(b"", |entry| {
        show(entry.name().bytes(), (!entry.is_directory()).then_some(entry.size().into()));
        count += 1;
        count < MOST_LISTED
    });
    count
}

fn entries(count: usize) -> &'static str {
    if count == 1 { "entry" } else { "entries" }
}

fn log_fat_volumes(device: &'static Device) -> usize {
    if volume_starts(device).next().is_none() {
        log!("    no FAT32 volume found (not FAT32 / unreadable).");
        return 0;
    }
    let mut volumes = 0;
    for (start, volume) in fat_volumes(device) {
        let count = show_entries(&volume, |_, _| {});
        if count == 0 {
            continue;
        }
        volumes += 1;
        log!("    FAT32 volume mounted (read-only) at start-LBA {start}: {count} root {}", entries(count));
        show_entries(&volume, |name, size| {
            let _ = write!(Log, "        ").and_then(|()| print_entry(&mut Log, name.escape_ascii(), size));
        });
    }
    volumes
}

fn log_all() {
    let count = find_all_once();
    log!("[ ok ] block devices: {count} present (browsable across all storage drivers).");
    let mut volumes = 0;
    for device in devices() {
        let (index, name, sectors) = (device.index, device.name(), device.sectors());
        match sectors {
            0 => log!("  blockdev {index}: {name}, capacity unknown"),
            _ => log!("  blockdev {index}: {name}, {sectors} sectors ({} MiB)", sectors / SECTORS_PER_MIB),
        }
        volumes += log_fat_volumes(device);
    }
    volumes += mount::log_other_volumes(|name, size| {
        let _ = write!(Log, "        ").and_then(|()| print_entry(&mut Log, name.escape_ascii(), size));
    });
    log!("[ ok ] blockdev browse: {volumes} volume(s) listed across {count} device(s).");
}

pub fn print_all(out: &mut impl Write) -> fmt::Result {
    writeln!(out, "block devices: {} present", find_all_once())?;
    for device in devices() {
        match device.sectors() {
            0 => writeln!(out, "  {}  (size unknown)", device.name())?,
            sectors => writeln!(out, "  {}  {} MiB", device.name(), sectors / SECTORS_PER_MIB)?,
        }
        for (start, volume) in fat_volumes(device) {
            let mut result = Ok(());
            let mut is_first = true;
            show_entries(&volume, |name, size| {
                let mut print = || {
                    if core::mem::take(&mut is_first) {
                        writeln!(out, "    FAT32 @ LBA {start}:")?;
                    }
                    let name = name.escape_ascii();
                    match size {
                        None => writeln!(out, "      {name}/"),
                        Some(size) => writeln!(out, "      {name}  ({size} bytes)"),
                    }
                };
                result = result.and_then(|()| print());
            });
            result?;
        }
    }
    Ok(())
}

fn log_partition(drive: ata::Drive, index: usize, scheme: &str, partition: &Partition) {
    let Partition { start, sectors, kind } = *partition;
    log!(
        "      part {index}: {scheme} drive {} type {kind:#04x} start-LBA {start} sectors {sectors} ({} MiB)",
        drive.index(),
        sectors / SECTORS_PER_MIB
    );
    let first = drive.sector(start).filter(has_boot_signature);
    match (Volume::open(drive, start).and_then(|volume| volume.find(b"HELLO.TXT")), first) {
        (Some(file), _) => log!("        FAT32 volume at start-LBA {start}: found HELLO.TXT ({} bytes)", file.size),
        (None, Some(first)) => {
            let kind = if first[FAT32_NAME_AT..].starts_with(FAT32_NAME) { " (FAT32 BPB)" } else { "" };
            log!("        partition first sector has 0x55AA boot signature{kind}");
        }
        (None, None) => {}
    }
}

fn log_ata_drive(drive: ata::Drive, place: &str, info: &ata::Info) {
    let (index, sectors, model) = (drive.index(), info.sectors, info.model().escape_ascii());
    let addresses = if info.has_long_addresses { " [LBA48]" } else { "" };
    log!("  ata{index} ({place}): {sectors} sectors ({} MiB){addresses}, model \"{model}\"", sectors / SECTORS_PER_MIB);
    let end = sectors.min(LEAST_LBA48_SECTOR);
    let table = partition::scan(&drive, |partition| partition.is_inside(end));
    let scheme = match table.scheme {
        Scheme::None => "none",
        Scheme::Mbr => "MBR",
        Scheme::Gpt => "GPT",
    };
    log!("    partition table: {scheme}, {} partition(s)", table.partitions().len());
    for (index, partition) in table.partitions().iter().enumerate() {
        log_partition(drive, index, scheme, partition);
    }
}

fn log_ata_drives() {
    let drives = || ata::Drive::ALL.into_iter().filter_map(|drive| Some((drive, ata::info(drive)?)));
    log!("[ ok ] ATA drives: {} present (probed all 4 legacy slots).", drives().count());
    for (drive, info) in drives() {
        let place = ["primary master", "primary slave", "secondary master", "secondary slave"][drive.index()];
        log_ata_drive(drive, place, info);
    }
}

export! {
    fn blockdev_enumerate() { log_all() }
    fn partition_enumerate() { log_ata_drives() }
}

export! {
    unsafe fn blockdev_format(out: *mut c_char, size: c_int) -> c_int { print_to(out, size, |out| print_all(out)) }
    unsafe fn blockdev_mounts_format(out: *mut c_char, size: c_int) -> c_int {
        print_to(out, size, |out| mount::print_all(out))
    }
}
