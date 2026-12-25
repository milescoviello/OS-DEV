use crate::{Disk, SECTOR, u32_at};

const ISO_SECTOR: usize = 2048;
const PER_ISO_SECTOR: u64 = (ISO_SECTOR / SECTOR) as u64;
const FIRST_DESCRIPTOR: u32 = 16;
const MOST_DESCRIPTORS: u32 = 16;
const SIGNATURE: &[u8] = b"CD001";
const IS_VOLUME: u8 = 1;
const IS_LAST: u8 = 255;
const ROOT_RECORD: usize = 156;
const RECORD: usize = 33;
const IS_DIRECTORY: u8 = 0x02;

type IsoSector = [u8; ISO_SECTOR];

#[derive(Clone, Copy)]
pub struct Found {
    first: u32,
    pub size: u32,
    pub is_directory: bool,
}

pub struct Volume<D> {
    disk: D,
    start: u64,
    root: Found,
}

/// A name ends before its version, and a dot without anything after it does not count.
fn shown(name: &[u8]) -> &[u8] {
    let name = name.split(|&byte| byte == b';').next().unwrap_or_default();
    name.strip_suffix(b".").unwrap_or(name)
}

fn records(sector: &IsoSector) -> impl Iterator<Item = (&[u8], Found)> {
    let mut rest = &sector[..];
    core::iter::from_fn(move || {
        let len = usize::from(*rest.first()?);
        let record = rest.get(..len).filter(|_| len > RECORD)?;
        rest = &rest[len..];
        Some(record)
    })
    .filter_map(|record| {
        let name = record.get(RECORD..RECORD + usize::from(record[32]))?;
        let found =
            Found { first: u32_at(record, 2), size: u32_at(record, 10), is_directory: record[25] & IS_DIRECTORY != 0 };
        (name != [0] && name != [1]).then(|| (shown(name), found))
    })
}

impl<D: Disk> Volume<D> {
    fn read_sector(disk: &D, start: u64, sector: u32) -> Option<IsoSector> {
        let mut out = [0; ISO_SECTOR];
        disk.read(start.checked_add(u64::from(sector) * PER_ISO_SECTOR)?, &mut out)?;
        Some(out)
    }

    pub fn open(disk: D, start: u64) -> Option<Self> {
        for index in 0..MOST_DESCRIPTORS {
            let descriptor = Self::read_sector(&disk, start, FIRST_DESCRIPTOR + index)?;
            if !descriptor[1..].starts_with(SIGNATURE) || descriptor[0] == IS_LAST {
                return None;
            }
            if descriptor[0] == IS_VOLUME {
                let record = &descriptor[ROOT_RECORD..];
                let root = Found { first: u32_at(record, 2), size: u32_at(record, 10), is_directory: true };
                return (root.first != 0 && root.size != 0).then_some(Self { disk, start, root });
            }
        }
        None
    }

    fn look<T>(&self, directory: Found, mut wanted: impl FnMut(&[u8], Found) -> Option<T>) -> Option<T> {
        for index in 0..directory.size.div_ceil(ISO_SECTOR as u32) {
            let sector = Self::read_sector(&self.disk, self.start, directory.first.checked_add(index)?)?;
            if let Some(found) = records(&sector).find_map(|(name, found)| wanted(name, found)) {
                return Some(found);
            }
        }
        None
    }

    pub fn find(&self, path: &[u8]) -> Option<Found> {
        path.split(|&byte| byte == b'/').filter(|name| !name.is_empty()).try_fold(self.root, |directory, wanted| {
            if !directory.is_directory {
                return None;
            }
            self.look(directory, |name, found| name.eq_ignore_ascii_case(wanted).then_some(found))
        })
    }

    pub fn list(&self, path: &[u8], mut wants_more: impl FnMut(&[u8], &Found) -> bool) -> Option<()> {
        let directory = self.find(path).filter(|found| found.is_directory)?;
        self.look(directory, |name, found| (!wants_more(name, &found)).then_some(()));
        Some(())
    }

    pub fn read(&self, path: &[u8], offset: u64, out: &mut [u8]) -> Option<usize> {
        let file = self.find(path).filter(|found| !found.is_directory)?;
        let rest = usize::try_from(u64::from(file.size).saturating_sub(offset)).ok()?;
        let len = rest.min(out.len());
        let mut within = (offset % ISO_SECTOR as u64) as usize;
        let mut sector = file.first.checked_add((offset / ISO_SECTOR as u64) as u32)?;
        let mut done = 0;
        while done < len {
            let content = Self::read_sector(&self.disk, self.start, sector)?;
            let part = (ISO_SECTOR - within).min(len - done);
            out[done..done + part].copy_from_slice(&content[within..within + part]);
            done += part;
            within = 0;
            sector = sector.checked_add(1)?;
        }
        Some(len)
    }
}
