use alloc::vec::Vec;
use core::ffi::{c_int, c_long, c_ulong};
use core::ops::Range;

use super::{Entry, Path, Result, inode_of, list, status};
use crate::user;

const HEADER: usize = 19;
const ALIGN: usize = 8;
const DIRECTORY: u8 = 4;
pub const FILE: u8 = 8;
pub const DEVICE: u8 = 2;
pub const BLOCKS: u8 = 6;
pub const LINK: u8 = 10;

fn add_record(records: &mut Vec<u8>, [inode, next]: [u64; 2], kind: u8, name: &[u8], room: usize) -> Option<()> {
    let len = (HEADER + name.len() + 1).next_multiple_of(ALIGN);
    let end = records.len() + len;
    (end <= room && records.try_reserve(len).is_ok()).then_some(())?;
    records.extend_from_slice(&inode.to_le_bytes());
    records.extend_from_slice(&next.to_le_bytes());
    records.extend_from_slice(&(len as u16).to_le_bytes());
    records.push(kind);
    records.extend_from_slice(name);
    records.resize(end, 0);
    Some(())
}

/// The boot volume already puts a slash behind the names of its directories.
fn add(records: &mut Vec<u8>, number: u64, entry: &Entry, room: usize) -> Option<()> {
    let (name, is_directory) = match entry.name.strip_suffix(b"/") {
        Some(name) => (name, true),
        None => (entry.name, entry.is_directory),
    };
    add_record(records, [number; 2], if is_directory { DIRECTORY } else { FILE }, name, room)
}

/// Programs compare the inodes here with those of `stat`.
pub fn all_for_linux(name: &[u8]) -> Result<Vec<u8>> {
    let mut records = Vec::new();
    let mut number = 0;
    let made_up =
        |entry: &[u8]| Path::new(&[name.strip_suffix(b"/").unwrap_or(name), b"/", entry]).map_or(1, |path| path.hash());
    let parent = name.iter().rposition(|&byte| byte == b'/').map_or(name, |slash| &name[..slash.max(1)]);
    for (shown, place) in [(&b"."[..], name), (b"..", parent)] {
        number += 1;
        let inode = status(place, true).map_or(1, |(status, path)| inode_of(&status, &path));
        add_record(&mut records, [inode.into(), number], DIRECTORY, shown, usize::MAX);
    }
    list(name, &mut |entry| {
        number += 1;
        let kind = if entry.is_directory { DIRECTORY } else { entry.kind };
        let inode = if entry.inode == 0 { made_up(entry.name) } else { entry.inode };
        add_record(&mut records, [inode.into(), number], kind, entry.name, usize::MAX).is_some()
    })?;
    Ok(records)
}

pub fn part_that_fits(records: &[u8], skip: u64, room: usize) -> (Range<usize>, u64) {
    let len_at = |at: usize| Some(usize::from(u16::from_le_bytes(*records.get(at + 16..)?.first_chunk()?)));
    let next = |&at: &usize| Some(at + len_at(at)?);
    let mut ends = core::iter::successors(Some(0), next);
    let start = ends.nth(skip as usize).unwrap_or(records.len());
    let fitting = core::iter::successors(Some(start), next).skip(1).take_while(|end| end - start <= room);
    let (count, end) = fitting.fold((0, start), |(count, _), end| (count + 1, end));
    (start..end, count)
}

/// The layout is that of Linux's `getdents64`. A program goes on with the number of the last record that it got.
fn records(name: &[u8], skip: u64, room: usize) -> Result<Vec<u8>> {
    let mut records = Vec::new();
    let mut number = 0;
    list(name, &mut |entry| {
        number += 1;
        number <= skip || add(&mut records, number, entry, room).is_some()
    })?;
    Ok(records)
}

pub fn getdents64(out: u64, room: c_ulong, skip: c_int) -> c_long {
    let found = records(b"", u64::try_from(skip).unwrap_or(0), room as usize);
    let written = |records: &Vec<u8>| user::write(out, records);
    found.ok().filter(written).map_or(-1, |records| records.len() as c_long)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_goes_on_where_it_stopped() {
        let mut all = Vec::new();
        for (number, name) in [&b"a"[..], b"longer-name", b"c"].into_iter().enumerate() {
            add_record(&mut all, [9, number as u64], 0, name, usize::MAX).unwrap();
        }
        assert_eq!(all.len(), 24 + 32 + 24);
        assert_eq!(part_that_fits(&all, 0, 60), (0..56, 2));
        assert_eq!(part_that_fits(&all, 1, 60), (24..80, 2));
        assert_eq!(part_that_fits(&all, 2, 10), (56..56, 0));
        assert_eq!(part_that_fits(&all, 3, 60), (80..80, 0));
        assert_eq!(part_that_fits(&all, 9, 60), (80..80, 0));
        assert_eq!(part_that_fits(&[], 0, 60), (0..0, 0));
    }

    #[test]
    fn records_end_before_the_room_does() {
        let mut out = Vec::new();
        let directory = Entry { is_directory: true, ..Entry::new(b"games", 0) };
        add(&mut out, 1, &directory, 64).unwrap();
        assert_eq!(out.len(), 32);
        assert_eq!(out[..19], [1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 32, 0, 4]);
        assert_eq!(out[19..], *b"games\0\0\0\0\0\0\0\0");
        add(&mut out, 2, &Entry::new(b"a.txt", 9), 64).unwrap();
        let mut other = Vec::new();
        add(&mut other, 1, &Entry::new(b"games/", 0), 64).unwrap();
        assert_eq!(other, out[..32]);
        assert!(add(&mut out, 3, &Entry::new(b"b", 0), 64).is_none());
        assert_eq!((out.len(), out[32 + 18]), (64, 8));
    }
}
