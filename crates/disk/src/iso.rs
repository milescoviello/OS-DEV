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
        let record = rest;
        rest = rest.get(len..).filter(|_| len > RECORD)?;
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

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::test_disk::TestDisk;
    use testkit::{Fold, Recording, Rng};

    const SECTORS: usize = 40;
    const NAMES: [&[u8]; 7] =
        [b"README.TXT;1", b"SUB", b"DEEP", b"NODOT.;1", b"lower.txt", b"A.B;12", b"LONG_NAME_WITHOUT_END.HTML;1"];
    const PATHS: [&str; 13] = [
        "",
        "/",
        "readme.txt",
        "/SUB",
        "sub/readme.txt",
        "SUB/DEEP/a.b",
        "nodot",
        "LOWER.TXT",
        "long_name_without_end.html",
        "none",
        "readme.txt/x",
        "sub//deep/",
        "deep/sub/sub/nodot",
    ];

    fn put(disc: &mut [u8], at: usize, name: &[u8], first: u32, size: u32, is_directory: bool) -> usize {
        let len = RECORD + name.len() + usize::from(name.len().is_multiple_of(2));
        let record = &mut disc[at..at + len];
        record[0] = len as u8;
        record[2..6].copy_from_slice(&first.to_le_bytes());
        record[10..14].copy_from_slice(&size.to_le_bytes());
        record[25] = if is_directory { IS_DIRECTORY } else { 0 };
        record[32] = name.len() as u8;
        record[RECORD..RECORD + name.len()].copy_from_slice(name);
        at + len
    }

    fn made_up(rng: &mut Rng) -> TestDisk {
        let disk = TestDisk::new(SECTORS * PER_ISO_SECTOR as usize);
        let mut data = disk.data.borrow_mut();
        let disc = &mut data[..];
        for (sector, other) in [(16, 0), (17, IS_LAST)] {
            let start = sector * ISO_SECTOR;
            disc[start] = if rng.below(4) == 0 { other } else { IS_VOLUME };
            disc[start + 1..start + 6].copy_from_slice(SIGNATURE);
            put(disc, start + ROOT_RECORD, &[0], 20, 4096, true);
        }
        for directory in [20, 22, 24] {
            let mut at = put(disc, directory * ISO_SECTOR, &[0], directory as u32, 4096, true);
            at = put(disc, at, &[1], 20, 4096, true);
            for (index, name) in NAMES.into_iter().enumerate() {
                let is_directory = index == 1 || index == 2;
                let first = if is_directory { 20 + 2 * rng.below(4) } else { 26 + rng.below(16) } as u32;
                let size = if is_directory { 4096 } else { rng.below(9000) as u32 };
                if index == 4 {
                    at = (directory + 1) * ISO_SECTOR;
                }
                at = put(disc, at, name, first, size, is_directory);
            }
        }
        for (at, byte) in disc.iter_mut().enumerate().skip(26 * ISO_SECTOR) {
            *byte = (at * 13 + (at >> 9)) as u8;
        }
        for _ in 0..rng.below(4) {
            let at = 16 * ISO_SECTOR + rng.below(10 * ISO_SECTOR as u32);
            disc[at] = rng.byte();
        }
        drop(data);
        disk
    }

    #[test]
    fn damaged_discs_read_as_in_the_c() {
        let mut recording = Recording::open("iso_discs");
        let mut rng = Rng::new(9660);
        for round in 0..20 {
            let mut fold = Fold::default();
            for _ in 0..100 {
                let disk = made_up(&mut rng);
                let volume = Volume::open(&disk, 0);
                fold.number(i64::from(volume.is_some()));
                let Some(volume) = volume else { continue };
                for path in PATHS.map(str::as_bytes) {
                    let found = volume.find(path);
                    fold.number(found.map_or(-1, |found| i64::from(found.is_directory)));
                    fold.number(found.map_or(0, |found| i64::from(found.size)));
                    let mut left = 8;
                    volume.list(path, |name, found| {
                        fold.bytes(name.split(|&byte| byte == 0).next().unwrap());
                        fold.number(i64::from(found.is_directory));
                        fold.number(if found.is_directory { 0 } else { i64::from(found.size) });
                        left -= 1;
                        left > 0
                    });
                    let mut content = std::vec![0; 7000];
                    let len = volume.read(path, 0, &mut content);
                    fold.number(len.map_or(-1, |len| len as i64));
                    if let Some(len @ 1..) = len {
                        fold.bytes(&content[..len]);
                        let mut part = [0; 700];
                        for offset in [1, 2047, 2048, 5000] {
                            let part_len = volume.read(path, offset as u64, &mut part).unwrap();
                            let end = len.min(offset + part.len());
                            assert!(part[..part_len].starts_with(content.get(offset..end).unwrap_or_default()));
                        }
                    }
                }
            }
            recording.check_fold(&std::format!("round {round}"), &mut fold);
        }
        recording.finish();
    }
}
