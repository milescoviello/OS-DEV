extern crate std;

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
fn changes_leave_the_same_disk_as_the_c() {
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
