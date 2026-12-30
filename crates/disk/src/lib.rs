#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod cache;
pub mod ext2;
pub mod fat;
pub mod iso;
pub mod journal;
pub mod partition;
pub mod raid;
pub mod sd;
pub mod sparse;
#[cfg(test)]
mod test_disk;

pub const SECTOR: usize = 512;
pub type Sector = [u8; SECTOR];

pub trait Disk {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()>;
    fn write(&self, first: u64, data: &[u8]) -> Option<()>;

    /// The disk can get it at any time until `flush`, and in any order.
    fn write_later(&self, first: u64, data: &[u8]) -> Option<()> {
        self.write(first, data)
    }

    fn flush(&self) -> Option<()> {
        Some(())
    }

    fn make_room(&self, _bytes: usize) {}

    /// Nobody needs what is there any more, and it may read as zeros from now on.
    fn forget(&self, _first: u64, _count: u64) {}

    /// Past every cache, for content that cannot be right.
    fn read_again(&self, first: u64, out: &mut [u8]) -> Option<()> {
        self.read(first, out)
    }

    fn sector(&self, at: u64) -> Option<Sector> {
        let mut sector = [0; SECTOR];
        self.read(at, &mut sector)?;
        Some(sector)
    }
}

impl<D: Disk> Disk for &D {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        (*self).read(first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        (*self).write(first, data)
    }

    fn write_later(&self, first: u64, data: &[u8]) -> Option<()> {
        (*self).write_later(first, data)
    }

    fn flush(&self) -> Option<()> {
        (*self).flush()
    }

    fn make_room(&self, bytes: usize) {
        (*self).make_room(bytes);
    }

    fn forget(&self, first: u64, count: u64) {
        (*self).forget(first, count);
    }

    fn read_again(&self, first: u64, out: &mut [u8]) -> Option<()> {
        (*self).read_again(first, out)
    }
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from(u16_at(bytes, at)) | u32::from(u16_at(bytes, at + 2)) << 16
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32_at(bytes, at)) | u64::from(u32_at(bytes, at + 4)) << 32
}

fn put_u16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn has_boot_signature(sector: &Sector) -> bool {
    sector.ends_with(&[0x55, 0xAA])
}
