use super::*;
use testkit::{Fold, Recording};

const ROOT: u32 = 2;
const RESERVED: u64 = 32;
const COPIES: u64 = 2;
const NAMES: [&RawName; 8] = [
    b"HELLO   TXT",
    b"A          ",
    b"SUB        ",
    b"..         ",
    b".          ",
    b"README  MAR",
    b"LONGNAMEBIN",
    b"X       Y  ",
];

/// Every sector follows from its number, so the C and this test read the same damaged volumes without an image.
struct MadeUp {
    seed: u64,
    sectors_per_copy: u32,
    sectors_per_cluster: u8,
    sectors: u32,
}

impl MadeUp {
    fn new(seed: u64) -> Self {
        let mut made_up = Self { seed, sectors_per_copy: 0, sectors_per_cluster: 0, sectors: 0 };
        made_up.sectors_per_copy = 1 + (made_up.mix(1, 0) % 3) as u32;
        made_up.sectors_per_cluster = 1 << (made_up.mix(2, 0) % 4);
        made_up.sectors = if made_up.mix(3, 0).is_multiple_of(8) { 10 } else { 40 + (made_up.mix(4, 0) % 3000) as u32 };
        made_up
    }

    fn mix(&self, kind: u64, number: u64) -> u64 {
        let mut mixed = self.seed.wrapping_add(kind << 32).wrapping_add(number).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        mixed = (mixed ^ mixed >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ mixed >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ mixed >> 31
    }

    fn entry(&self, number: u64, entry: &mut [u8]) {
        let mixed = self.mix(6, number);
        entry[..NAME].copy_from_slice(NAMES[(mixed % 8) as usize]);
        entry[11] = if mixed >> 8 & 3 == 0 || matches!(mixed % 8, 1..5) { IS_DIRECTORY } else { 0x20 };
        match mixed >> 16 & 31 {
            0 => entry[0] = NO_MORE_ENTRIES,
            1 | 2 => entry[0] = DELETED,
            3 => entry[11] = 0x0F,
            4 => entry[11] = 0x08,
            _ => {}
        }
        let cluster = if mixed >> 24 & 15 == 0 { 0 } else { ROOT + (mixed >> 32) as u32 % 40 };
        entry[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
        entry[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
        entry[28..32].copy_from_slice(&((mixed >> 40) as u32 % 9000).to_le_bytes());
    }

    fn link(&self, cluster: u64) -> u32 {
        let mixed = self.mix(5, cluster);
        match mixed % 8 {
            0 | 1 => 0x0FFF_FFFF,
            2 => ROOT + (mixed >> 32) as u32 % 60,
            _ => cluster as u32 + 1,
        }
    }
}

impl Disk for MadeUp {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        let data = RESERVED + COPIES * u64::from(self.sectors_per_copy);
        out.fill(0);
        match first {
            0 => {
                out[11..13].copy_from_slice(&512u16.to_le_bytes());
                out[13] = self.sectors_per_cluster;
                out[14] = RESERVED as u8;
                out[16] = COPIES as u8;
                out[32..36].copy_from_slice(&self.sectors.to_le_bytes());
                out[36..40].copy_from_slice(&self.sectors_per_copy.to_le_bytes());
                out[44] = ROOT as u8;
                out[510..].copy_from_slice(&[0x55, 0xAA]);
            }
            _ if !(RESERVED..2000).contains(&first) => return None,
            _ if first < data => {
                let cluster = (first - RESERVED) * 128;
                (cluster..).zip(out.as_chunks_mut::<LINK>().0).for_each(|(cluster, link)| {
                    *link = self.link(cluster).to_le_bytes();
                });
            }
            _ => {
                (first * 16..).zip(out.as_chunks_mut::<ENTRY>().0).for_each(|(number, entry)| self.entry(number, entry))
            }
        }
        Some(())
    }

    fn write(&self, _: u64, _: &[u8]) -> Option<()> {
        None
    }
}

#[test]
fn damaged_volumes_read_as_in_the_c() {
    extern crate std;
    let mut recording = Recording::open("fat_volumes");
    for round in 0..20 {
        let mut fold = Fold::default();
        for seed in 0..100 {
            let volume = Volume::open(MadeUp::new(round * 100 + seed), 0).unwrap();
            for path in [
                "",
                "/",
                "hello.txt",
                "/Sub",
                "sub/hello.txt",
                "sub/../hello.txt",
                "a/sub/",
                "sub/./readme.markdown",
                "nothing.txt",
                "a/a/a/longnamexyz.bin",
                "x.y/",
                "x.y",
                "hello.txt/.",
                "a/../../sub",
                "a//sub//x.y",
            ] {
                let path = path.as_bytes();
                let found = volume.find(path);
                fold.number(found.map_or(-1, |found| i64::from(found.is_directory)));
                fold.number(found.map_or(0, |found| i64::from(found.size)));
                let mut left = 64;
                volume.list(path, |entry| {
                    fold.bytes(entry.name().bytes());
                    fold.number(i64::from(entry.is_directory()));
                    fold.number(if entry.is_directory() { 0 } else { i64::from(entry.size()) });
                    left -= 1;
                    left > 0
                });
                let mut content = std::vec![0; 5000];
                let len = volume.read(path, 0, &mut content);
                fold.number(len.map_or(-1, |len| len as i64));
                fold.bytes(&content);
                let Some(len) = len else { continue };
                for offset in [1, 511, 512, 700, 4096, 4999] {
                    let mut part = std::vec![0; 900];
                    let part_len = volume.read(path, offset as u64, &mut part).unwrap();
                    let expected = &content[offset.min(len)..len.min(offset + 900)];
                    assert!(part[..part_len].starts_with(expected));
                }
            }
        }
        recording.check_fold(&std::format!("round {round}"), &mut fold);
    }
    recording.finish();
}
