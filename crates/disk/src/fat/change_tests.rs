extern crate std;

use core::cell::Cell;
use std::format;
use std::string::String;
use std::vec::Vec;

use super::*;
use crate::journal::Journal;
use crate::test_disk::TestDisk;
use testkit::{Fold, Recording, Rng};

const SECTORS: usize = 1200;
const VOLUME: usize = 1100;
const DIRECTORIES: [&str; 5] = ["", "/", "SUB/", "/SUB/DEEP/", "OTHER/"];
const NAMES: [&str; 12] =
    ["A.TXT", "b.txt", "SUB", "DEEP", "OTHER", "LONGNAME.BIN", "longername.html", "C", "D.D", "E1", "E2", "E3"];

fn new_disk(sectors_per_cluster: u8) -> TestDisk {
    let disk = TestDisk::new(SECTORS);
    let mut data = disk.data.borrow_mut();
    data[11..17].copy_from_slice(&[0, 2, sectors_per_cluster, 4, 0, 2]);
    data[32..36].copy_from_slice(&(VOLUME as u32).to_le_bytes());
    data[36] = 9;
    data[44] = 2;
    data[510..512].copy_from_slice(&[0x55, 0xAA]);
    for start in [4 * SECTOR, 13 * SECTOR] {
        for (index, link) in [0x0FFF_FFF8, u32::MAX, 0x0FFF_FFF8].into_iter().enumerate() {
            data[start + index * 4..][..4].copy_from_slice(&link.to_le_bytes());
        }
    }
    drop(data);
    disk
}

fn open<D: Disk + Copy>(disk: D) -> Writer<D> {
    let end = Volume::open(disk, 0).unwrap().end();
    let (journal, _) = Journal::open(disk, end).unwrap();
    Writer::new(Volume::open(journal, 0).unwrap())
}

fn path(rng: &mut Rng) -> String {
    let directory = DIRECTORIES[rng.below(5)];
    format!("{directory}{}", NAMES[rng.below(12)])
}

fn contents() -> Vec<u8> {
    (0..40_000).map(|i| (i * 7 + (i >> 8)) as u8).collect()
}

#[test]
fn changes_leave_the_recorded_disk() {
    let mut recording = Recording::open("fat_changes");
    let data = contents();
    let mut rng = Rng::new(42);
    for round in 0..24 {
        let mut fold = Fold::default();
        let disk = new_disk(1 << (round % 4));
        let mut writer = open(&disk);
        let mut current = writer.volume().root();
        for _ in 0..250 {
            let kind = rng.below(16);
            let path = path(&mut rng);
            let path = path.as_bytes();
            let result = |done: Option<()>| if done.is_some() { 0 } else { -1 };
            let number = match kind {
                0..6 => {
                    let limit = if rng.below(8) == 0 { 40_000 } else { 3000 };
                    let len = rng.below(limit);
                    writer.write(current, path, &data[..len], Stamp::default()).map_or(-1, |()| len as i64)
                }
                6..9 => result(writer.remove(current, path)),
                9..11 => result(writer.make_directory(current, path, Stamp::default())),
                11 => result(writer.rename(current, path, NAMES[rng.below(12)].as_bytes())),
                12 => {
                    let found = writer.volume().find_from(current, DIRECTORIES[rng.below(5)].as_bytes());
                    current = found.map_or(current, |found| found.first_cluster);
                    result(found.map(|_| ()))
                }
                13 | 14 => {
                    let offset = rng.below(5000) as u64;
                    let mut out = std::vec![0; rng.below(9000)];
                    let file = writer.volume().find_from(current, path).filter(|found| !found.is_directory);
                    let len = file.and_then(|file| writer.volume().read_file(&file, offset, &mut out));
                    if let Some(len @ 1..) = len {
                        fold.bytes(&out[..len]);
                    }
                    len.map_or(-1, |len| len as i64)
                }
                _ => {
                    let (free, total) = writer.free_and_total_bytes();
                    fold.number(free as i64);
                    fold.number(total as i64);
                    0
                }
            };
            fold.number(number);
            fold.bytes(&disk.data.borrow()[..VOLUME * SECTOR]);
        }
        recording.check_fold(&format!("round {round}"), &mut fold);
    }
    recording.finish();
}

struct UntilPowerFails<'a> {
    disk: &'a TestDisk,
    writes_left: Cell<usize>,
}

impl Disk for &UntilPowerFails<'_> {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        self.disk.read(first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        let left = self.writes_left.get();
        if left == 0 {
            return Some(());
        }
        self.writes_left.set(left - 1);
        self.disk.write(first, data)
    }
}

fn read(disk: &TestDisk, path: &[u8]) -> Option<Vec<u8>> {
    let writer = open(disk);
    let file = writer.volume().find(path)?;
    let mut content = std::vec![0; file.size as usize];
    let len = writer.volume().read_file(&file, 0, &mut content)?;
    (len == content.len()).then_some(content)
}

#[test]
fn a_file_has_its_old_or_its_new_content_when_the_power_fails() {
    let data = contents();
    for (old, new) in [(700, 3000), (3000, 0), (20_000, 900), (900, 20_000), (20_000, 18_000)] {
        let (old, new) = (&data[..old], &data[data.len() - new..]);
        let mut has_new = false;
        for writes in 0.. {
            let disk = new_disk(1);
            for (name, content) in [(&b"OTHER.TXT"[..], &data[..5000]), (b"FILE.TXT", old)] {
                open(&disk).write(2, name, content, Stamp::default()).unwrap();
            }
            let failing = UntilPowerFails { disk: &disk, writes_left: Cell::new(writes) };
            open(&failing).write(2, b"FILE.TXT", new, Stamp::default()).unwrap();
            let found = read(&disk, b"FILE.TXT").unwrap();
            assert!(found == old || found == new, "neither content after {writes} writes");
            assert!(found == new || !has_new, "the old content is back after {writes} writes");
            assert!(read(&disk, b"OTHER.TXT").unwrap() == data[..5000]);
            has_new = found == new;
            if failing.writes_left.get() > 0 {
                break;
            }
        }
        assert!(has_new);
    }
}

#[test]
fn a_file_that_does_not_fit_keeps_its_old_content() {
    let data = contents();
    let disk = new_disk(1);
    let much = data.repeat(15);
    open(&disk).write(2, b"FILE.TXT", &data[..3000], Stamp::default()).unwrap();
    let free = open(&disk).free_and_total_bytes();
    assert!(much.len() as u64 > free.0);
    assert!(open(&disk).write(2, b"FILE.TXT", &much, Stamp::default()).is_none());
    assert!(read(&disk, b"FILE.TXT").unwrap() == data[..3000]);
    assert_eq!(open(&disk).free_and_total_bytes(), free);
}
