use super::devices;
use super::names::{self, Named};

const SECTOR: u64 = 512;

pub struct Region {
    device: usize,
    start: u64,
    pub sectors: u64,
    pub number: (u32, u32),
}

pub fn is_name(name: &[u8]) -> bool {
    [&b"sd"[..], b"vd", b"nvme", b"mmcblk", b"sr"].iter().any(|start| name.starts_with(start))
}

pub fn find(name: &[u8]) -> Option<Region> {
    let of_disk = |disk: Named| {
        if disk.name.as_bytes() == name {
            return Some(Region { device: disk.device(), start: 0, sectors: disk.sectors, number: disk.number });
        }
        let part = disk.parts.iter().find(|part| part.name.as_bytes() == name)?;
        Some(Region { device: disk.device(), start: part.start, sectors: part.sectors, number: part.number })
    };
    if is_name(name) { names::all().into_iter().find_map(of_disk) } else { None }
}

impl Region {
    pub fn bytes(&self) -> u64 {
        self.sectors * SECTOR
    }

    pub fn volume(&self) -> Option<usize> {
        super::mount::at(self.device, self.start)
    }

    pub fn read(&self, offset: u64, out: &mut [u8]) -> Option<usize> {
        let device = devices().find(|device| device.index == self.device)?;
        let len = self.bytes().saturating_sub(offset).min(out.len() as u64) as usize;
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
