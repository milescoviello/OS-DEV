use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write};
use core::iter;

use disk::partition;

use super::driver::Driver;
use super::{Device, devices, find_all_once, loops, mount};

pub const MOST_PARTITIONS: usize = 15;
pub const IMAGES: u32 = 7;

pub struct Named {
    device: usize,
    pub name: String,
    pub number: (u32, u32),
    pub model: &'static str,
    pub sectors: u64,
    pub can_write: bool,
    pub is_removable: bool,
    pub parts: Vec<Part>,
}

pub struct Part {
    pub name: String,
    pub index: usize,
    pub number: (u32, u32),
    pub start: u64,
    pub sectors: u64,
}

struct Series {
    first: &'static str,
    major: u32,
    /// Between the name of the disk, which ends with a digit, and the number of the partition.
    link: &'static str,
}

const fn series_of(driver: Driver) -> Series {
    match driver {
        Driver::VirtioBlk => Series { first: "vda", major: 254, link: "" },
        Driver::Nvme => Series { first: "nvme0n1", major: 259, link: "p" },
        Driver::SdCard(_) => Series { first: "mmcblk0", major: 179, link: "p" },
        Driver::CdRom(_) => Series { first: "sr0", major: 11, link: "" },
        Driver::Loop(_) => Series { first: "loop0", major: IMAGES, link: "p" },
        _ => Series { first: "sda", major: 8, link: "" },
    }
}

fn name_of(series: &Series, index: u8) -> String {
    let (start, last) = series.first.split_at(series.first.len() - 1);
    let last = last.bytes().next().unwrap_or(b'a').saturating_add(index);
    format!("{start}{}", char::from(last))
}

fn named(device: &'static Device, index: u8) -> Named {
    let series = series_of(device.driver);
    let name = name_of(&series, index);
    let first = u32::from(index) * (MOST_PARTITIONS as u32 + 1);
    let sectors = device.sectors();
    let table = partition::scan(&device, |partition| sectors == 0 || partition.start < sectors);
    let parts = table.partitions().iter().take(MOST_PARTITIONS).enumerate();
    let parts = parts.map(|(at, partition)| Part {
        name: format!("{name}{}{}", series.link, at + 1),
        index: at + 1,
        number: (series.major, first + at as u32 + 1),
        start: partition.start,
        sectors: partition.sectors,
    });
    Named {
        device: device.index,
        parts: parts.collect(),
        name,
        number: (series.major, first),
        model: device.name(),
        sectors,
        can_write: device.driver.can_write(),
        is_removable: matches!(
            device.driver,
            Driver::UsbXhci(_) | Driver::UsbEhci | Driver::UsbUhci | Driver::SdCard(_)
        ),
    }
}

/// As on Linux, an image has one number, and those of its partitions come from the numbers that all disks share.
fn named_image(device: &'static Device, number: usize) -> Named {
    const SHARED: u32 = 259;
    const FIRST: u32 = 1024;
    let mut image = named(device, number as u8);
    for part in &mut image.parts {
        part.number = (SHARED, FIRST + part.number.1);
    }
    Named { number: (IMAGES, number as u32), ..image }
}

impl Named {
    pub fn image(&self) -> Option<usize> {
        (self.number.0 == IMAGES).then_some(self.number.1 as usize)
    }

    pub fn device(&self) -> usize {
        self.device
    }
}

pub fn all() -> Vec<Named> {
    find_all_once();
    let mut disks: Vec<Named> = Vec::new();
    for device in devices() {
        if let Driver::Loop(number) = device.driver {
            if loops::setup(number).is_some() {
                disks.push(named_image(device, number));
            }
            continue;
        }
        let major = series_of(device.driver).major;
        let before = disks.iter().filter(|disk| disk.number.0 == major).count();
        disks.push(named(device, before as u8));
    }
    disks
}

pub fn of_volume(index: usize) -> Option<(String, (u32, u32))> {
    let (device, start) = mount::place_of(index)?;
    let disk = all().into_iter().find(|disk| disk.device == device)?;
    let part = disk.parts.into_iter().find(|part| part.start == start);
    Some(part.map_or((disk.name, disk.number), |part| (part.name, part.number)))
}

pub fn print_for_linux(out: &mut dyn Write) -> fmt::Result {
    writeln!(out, "major minor  #blocks  name\n")?;
    for disk in all() {
        let parts = disk.parts.iter().map(|part| (part.number, part.sectors, &part.name));
        for ((major, minor), sectors, name) in iter::once((disk.number, disk.sectors, &disk.name)).chain(parts) {
            writeln!(out, "{major:4}  {minor:7} {:10} {name}", sectors / 2)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disks_are_counted_in_their_series() {
        let name = |driver, index| name_of(&series_of(driver), index);
        assert_eq!(name(Driver::UsbXhci(0), 0), "sda");
        assert_eq!(name(Driver::Ahci(1), 2), "sdc");
        assert_eq!(name(Driver::Nvme, 0), "nvme0n1");
        assert_eq!(name(Driver::SdCard(1), 1), "mmcblk1");
    }
}
