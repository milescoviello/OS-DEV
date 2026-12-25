use alloc::vec;
use alloc::vec::Vec;

use super::write::{IS_FILE, new_entry};
use super::{ENTRY, FIRST_CLUSTER, LINK, NAME, RawName, Stamp};
use crate::{SECTOR, put_u16, put_u32};

const SECTORS: u32 = 131_072;
const SECTORS_FOR_THE_JOURNAL: u32 = 128;
const VOLUME: u32 = SECTORS - SECTORS_FOR_THE_JOURNAL;
const RESERVED: u32 = 32;
const COPIES: u32 = 2;
const END: u32 = 0x0FFF_FFFF;
const ENTRIES_PER_CLUSTER: usize = SECTOR / ENTRY;

pub struct File {
    name: RawName,
    content: Vec<u8>,
}

impl File {
    pub fn new(name: &[u8], content: Vec<u8>) -> Option<Self> {
        let dot = name.iter().rposition(|&byte| byte == b'.');
        let (start, end) = (&name[..dot.unwrap_or(name.len())], dot.map_or(&[][..], |dot| &name[dot + 1..]));
        if start.is_empty() || start.len() > 8 || end.len() > NAME - 8 {
            return None;
        }
        let mut name = [b' '; NAME];
        name[..start.len()].copy_from_slice(start);
        name[8..8 + end.len()].copy_from_slice(end);
        name.make_ascii_uppercase();
        Some(Self { name, content })
    }
}

fn clusters(sectors_per_copy: u32) -> u32 {
    VOLUME - RESERVED - COPIES * sectors_per_copy
}

fn sectors_per_copy() -> u32 {
    let needed = |sectors| ((clusters(sectors) + FIRST_CLUSTER) * LINK as u32).div_ceil(SECTOR as u32);
    let mut sectors = 1;
    while needed(sectors) > sectors {
        sectors = needed(sectors);
    }
    sectors
}

fn first_sector(out: &mut [u8]) {
    out[..11].copy_from_slice(b"\xEB\x58\x90OSDEV1.0");
    put_u16(out, 11, SECTOR as u16);
    out[13] = 1;
    put_u16(out, 14, RESERVED as u16);
    out[16] = COPIES as u8;
    out[21] = 0xF8;
    put_u16(out, 24, 32);
    put_u16(out, 26, 2);
    put_u32(out, 32, VOLUME);
    put_u32(out, 36, sectors_per_copy());
    put_u32(out, 44, FIRST_CLUSTER);
    put_u16(out, 48, 1);
    put_u16(out, 50, 6);
    out[64] = 0x80;
    out[66] = 0x29;
    put_u32(out, 67, 0x1234_5678);
    out[71..90].copy_from_slice(b"OSDEV VOL  FAT32   ");
    put_u16(out, 510, 0xAA55);
}

#[derive(Debug, PartialEq)]
pub struct DoesNotFit {
    pub index: usize,
}

pub fn volume_with(files: &[File], stamp: Stamp) -> Result<Vec<u8>, DoesNotFit> {
    let sectors_per_copy = sectors_per_copy();
    let data = (RESERVED + COPIES * sectors_per_copy) as usize * SECTOR;
    let room = clusters(sectors_per_copy) as usize;
    let mut image = vec![0; SECTORS as usize * SECTOR];
    first_sector(&mut image);

    let mut links = Vec::from([0x0FFF_FFF8, END]);
    let mut add_chain = |len: usize| {
        let first = links.len();
        links.extend((first + 1..first + len).map(|next| next as u32).chain([END]));
        first
    };
    let mut used = files.len() / ENTRIES_PER_CLUSTER + 1;
    add_chain(used);
    for (index, File { name, content }) in files.iter().enumerate() {
        let len = content.len().div_ceil(SECTOR).max(1);
        used += len;
        if used > room {
            return Err(DoesNotFit { index });
        }
        let first = add_chain(len);
        let start = data + (first - FIRST_CLUSTER as usize) * SECTOR;
        image[start..start + content.len()].copy_from_slice(content);
        let entry = new_entry(name, IS_FILE, first as u32, content.len() as u32, stamp);
        image[data + index * ENTRY..][..ENTRY].copy_from_slice(&entry);
    }
    for copy in 0..COPIES {
        let start = (RESERVED + copy * sectors_per_copy) as usize * SECTOR;
        for (link, place) in links.iter().zip(image[start..].as_chunks_mut().0) {
            *place = u32::to_le_bytes(*link);
        }
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    extern crate std;

    use testkit::{Fold, Recording};

    use super::*;
    use crate::fat::Volume;
    use crate::test_disk::TestDisk;

    fn content(len: usize) -> Vec<u8> {
        (0..len).map(|at| (at * 7 + at / 251) as u8).collect()
    }

    #[test]
    fn the_image_is_the_one_of_the_c_and_can_be_read() {
        let names = (0..20).map(|number| std::format!("file{number}.txt"));
        let files: Vec<(std::string::String, Vec<u8>)> =
            names.zip((0..20).map(|number| content(number * 300))).collect();
        let added: Vec<File> =
            files.iter().map(|(name, content)| File::new(name.as_bytes(), content.clone()).unwrap()).collect();
        let image = volume_with(&added, Stamp::new([2026, 12, 25, 16, 20, 30])).unwrap();
        let mut fold = Fold::default();
        fold.bytes(&image);
        Recording::open("disk_image").check_fold("20 files", &mut fold);

        let disk = TestDisk::new(0);
        disk.data.replace(image);
        let volume = Volume::open(&disk, 0).unwrap();
        for (name, content) in files {
            let mut out = std::vec![0; content.len() + 1];
            assert_eq!(volume.read(name.as_bytes(), 0, &mut out), Some(content.len()));
            assert!(out.starts_with(&content));
        }
    }

    #[test]
    fn names_and_files_that_do_not_fit_are_refused() {
        for name in [&b"toolongname"[..], b".txt", b"a.html", b""] {
            assert!(File::new(name, Vec::new()).is_none());
        }
        let files = [File::new(b"a", Vec::new()).unwrap(), File::new(b"b", std::vec![0; 1 << 26]).unwrap()];
        assert_eq!(volume_with(&files, Stamp::default()).err(), Some(DoesNotFit { index: 1 }));
    }
}
