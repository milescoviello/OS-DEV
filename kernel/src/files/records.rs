use alloc::vec::Vec;
use core::ffi::{c_int, c_long, c_ulong};

use capi::export;

use super::{Entry, Result, list};
use crate::user;

const HEADER: usize = 19;
const ALIGN: usize = 8;
const DIRECTORY: u8 = 4;
const FILE: u8 = 8;

/// The boot volume already puts a slash behind the names of its directories.
fn add(records: &mut Vec<u8>, number: u64, entry: &Entry, room: usize) -> Option<()> {
    let (name, is_directory) = match entry.name.strip_suffix(b"/") {
        Some(name) => (name, true),
        None => (entry.name, entry.is_directory),
    };
    let len = (HEADER + name.len() + 1).next_multiple_of(ALIGN);
    let end = records.len() + len;
    (end <= room && records.try_reserve(len).is_ok()).then_some(())?;
    records.extend_from_slice(&number.to_le_bytes());
    records.extend_from_slice(&number.to_le_bytes());
    records.extend_from_slice(&(len as u16).to_le_bytes());
    records.push(if is_directory { DIRECTORY } else { FILE });
    records.extend_from_slice(name);
    records.resize(end, 0);
    Some(())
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

export! {
    fn app_getdents64(out: u64, room: c_ulong, skip: c_int) -> c_long {
        let found = records(b"", u64::try_from(skip).unwrap_or(0), room as usize);
        let written = |records: &Vec<u8>| user::write(out, records);
        found.ok().filter(written).map_or(-1, |records| records.len() as c_long)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
