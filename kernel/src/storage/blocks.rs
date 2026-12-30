use core::ops::Range;

use super::names::{self, Named};
use super::{Device, devices, loops, mount};

const SECTOR: u64 = 512;

pub struct Region {
    device: Option<usize>,
    start: u64,
    pub sectors: u64,
    pub number: (u32, u32),
}

pub fn is_name(name: &[u8]) -> bool {
    [&b"sd"[..], b"vd", b"nvme", b"mmcblk", b"sr", b"loop"].iter().any(|start| name.starts_with(start))
}

pub fn find(name: &[u8]) -> Option<Region> {
    let of_disk = |disk: Named| {
        if disk.name.as_bytes() == name {
            return Some(Region { device: Some(disk.device()), start: 0, sectors: disk.sectors, number: disk.number });
        }
        let part = disk.parts.iter().find(|part| part.name.as_bytes() == name)?;
        Some(Region { device: Some(disk.device()), start: part.start, sectors: part.sectors, number: part.number })
    };
    let without_image = || {
        let number = (names::IMAGES, loops::number(name)? as u32);
        Some(Region { device: None, start: 0, sectors: 0, number })
    };
    if is_name(name) { names::all().into_iter().find_map(of_disk).or_else(without_image) } else { None }
}

impl Region {
    pub fn bytes(&self) -> u64 {
        self.sectors * SECTOR
    }

    pub fn volume(&self) -> Option<usize> {
        mount::at(self.device?, self.start)
    }

    fn sectors_on_disk(&self) -> Range<u64> {
        self.start..self.start + self.sectors
    }

    pub fn is_in_use(&self) -> bool {
        self.device.is_some_and(|device| mount::is_any_in_use(device, &self.sectors_on_disk()))
    }

    pub fn can_be_written(&self) -> bool {
        self.disk().is_none_or(|disk| disk.driver.can_write())
    }

    fn disk(&self) -> Option<&'static Device> {
        devices().find(|device| Some(device.index) == self.device)
    }

    fn len_at(&self, offset: u64, wanted: usize) -> usize {
        self.bytes().saturating_sub(offset).min(wanted as u64) as usize
    }

    pub fn write(&self, offset: u64, data: &[u8]) -> Option<usize> {
        let mut rest = &data[..self.len_at(offset, data.len())];
        if rest.is_empty() {
            return Some(0);
        }
        let device = self.disk().filter(|_| self.can_be_written() && !self.is_in_use())?;
        mount::let_go(device.index, &self.sectors_on_disk());
        let (len, mut at) = (rest.len(), offset);
        while !rest.is_empty() {
            let (sector, skipped) = (self.start + at / SECTOR, (at % SECTOR) as usize);
            let whole = rest.len() / SECTOR as usize * SECTOR as usize;
            let written = if skipped == 0 && whole > 0 {
                device.write_later(sector, &rest[..whole])?;
                whole
            } else {
                let mut part = [0; SECTOR as usize];
                device.read(sector, &mut part)?;
                let moved = (part.len() - skipped).min(rest.len());
                part[skipped..skipped + moved].copy_from_slice(&rest[..moved]);
                device.write_later(sector, &part)?;
                moved
            };
            (rest, at) = (&rest[written..], at + written as u64);
        }
        Some(len)
    }

    pub fn read(&self, offset: u64, out: &mut [u8]) -> Option<usize> {
        let len = self.len_at(offset, out.len());
        if len == 0 {
            return Some(0);
        }
        let device = self.disk()?;
        let mut done = 0;
        while done < len {
            let at = offset + done as u64;
            let (sector, skipped) = (self.start + at / SECTOR, (at % SECTOR) as usize);
            let whole = (len - done) / SECTOR as usize * SECTOR as usize;
            if skipped == 0 && whole > 0 {
                device.read(sector, &mut out[done..done + whole])?;
                done += whole;
                continue;
            }
            let mut part = [0; SECTOR as usize];
            device.read(sector, &mut part)?;
            let moved = (part.len() - skipped).min(len - done);
            out[done..done + moved].copy_from_slice(&part[skipped..skipped + moved]);
            done += moved;
        }
        Some(len)
    }
}
