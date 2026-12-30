extern crate std;

use core::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::format;
use std::string::String;
use std::sync::Mutex;
use std::vec::Vec;

use super::*;
use crate::test_disk::TestDisk;
use crate::{put_u16, put_u32};
use testkit::{Fold, Recording, Rng};

const NOW: Time = Time { seconds: 1_700_000_000, ns: 123_456_789 };

type Place = (u32, InodeNumber, Vec<u8>);

struct Remembered(Mutex<BTreeMap<Place, Option<Child>>>);

fn place_of(name: NameIn) -> Place {
    (name.volume, name.directory, name.name.to_vec())
}

impl KnownNames for Remembered {
    fn get(&self, name: NameIn) -> Option<Option<Child>> {
        self.0.lock().unwrap().get(&place_of(name)).copied()
    }

    fn keep(&self, name: NameIn, child: Option<Child>, is_true: &dyn Fn() -> bool) {
        assert!(is_true());
        self.0.lock().unwrap().insert(place_of(name), child);
    }

    fn forget(&self, name: NameIn) {
        self.0.lock().unwrap().remove(&place_of(name));
    }
}

const DIRECTORIES: [&str; 6] = ["", "/", "sub/", "/sub/deep/", "other/", "link/"];
const NAMES: [&str; 12] = [
    "a",
    "b.txt",
    "sub",
    "deep",
    "other",
    "link",
    "a name with spaces.html",
    "c",
    "d.d",
    "e1",
    "e2",
    "a-long-name-that-takes-much-of-a-directory-block-0123456789-0123456789-0123456789-0123456789-0123456789",
];
const ATTRIBUTES: [&[u8]; 4] = [b"user.a", b"user.comment", b"user.b", b"system.c"];
const MOST_SHOWN: usize = 64;

#[derive(Default)]
struct SparseDisk(RefCell<HashMap<u64, Sector>>);

impl Disk for SparseDisk {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        let sectors = self.0.borrow();
        for (out, at) in out.as_chunks_mut::<SECTOR>().0.iter_mut().zip(first..) {
            *out = sectors.get(&at).copied().unwrap_or([0; SECTOR]);
        }
        Some(())
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        self.0.borrow_mut().extend((first..).zip(data.as_chunks::<SECTOR>().0.iter().copied()));
        Some(())
    }
}

#[derive(Clone, Copy)]
struct Shape {
    block_size: usize,
    inode_size: usize,
    has_extents: bool,
    blocks: u32,
    blocks_per_group: u32,
    inodes_per_group: u32,
    full_groups: u32,
}

impl Shape {
    fn format(self, disk: &impl Disk) {
        let change = |byte: u64, change: &dyn Fn(&mut [u8])| {
            let at = byte / SECTOR as u64;
            let mut sector = disk.sector(at).unwrap();
            change(&mut sector[(byte % SECTOR as u64) as usize..]);
            disk.write(at, &sector).unwrap();
        };
        let use_bits = |bitmap: u64, count: u32| {
            for byte in 0..count.div_ceil(8) {
                let bits = (count - byte * 8).min(8);
                change(bitmap + u64::from(byte), &|at| at[0] = ((1u16 << bits) - 1) as u8);
            }
        };
        let block_size = self.block_size as u64;
        let first = u32::from(self.block_size == 1024);
        let all = self.blocks - first;
        let groups = all.div_ceil(self.blocks_per_group);
        let table_blocks = (self.inodes_per_group as usize * self.inode_size).div_ceil(self.block_size) as u32;
        let (mut free_blocks, mut free_inodes) = (0, 0);
        for group in 0..groups {
            let before = group * self.blocks_per_group;
            let count = (all - before).min(self.blocks_per_group);
            let is_first = group == 0;
            let meta = first + before + if is_first { 2 } else { 0 };
            let used = meta + 2 + table_blocks - first - before + u32::from(is_first);
            let used = if group < self.full_groups { count } else { used };
            let inodes = if is_first { 10 } else { 0 };
            use_bits(u64::from(meta) * block_size, used);
            use_bits(u64::from(meta + 1) * block_size, inodes);
            change(u64::from(first + 1) * block_size + u64::from(group) * 32, &|at| {
                (0..3).for_each(|index| put_u32(at, index * 4, meta + index as u32));
                put_u16(at, 12, (count - used) as u16);
                put_u16(at, 14, (self.inodes_per_group - inodes) as u16);
                put_u16(at, 16, is_first.into());
            });
            free_blocks += count - used;
            free_inodes += self.inodes_per_group - inodes;
        }
        change(1024, &|at| {
            let words = [
                (0, groups * self.inodes_per_group),
                (4, self.blocks),
                (12, free_blocks),
                (16, free_inodes),
                (20, first),
                (24, self.block_size as u32 / 2048),
                (32, self.blocks_per_group),
                (40, self.inodes_per_group),
                (56, MAGIC.into()),
                (76, 1),
                (84, 11),
                (88, self.inode_size as u32),
                (96, if self.has_extents { 0x42 } else { 2 }),
            ];
            words.into_iter().for_each(|(field, value)| put_u32(at, field, value));
        });
        let table = first + 4;
        let root = table + table_blocks;
        change(u64::from(table) * block_size + self.inode_size as u64, &|at| {
            put_u16(at, 0, 0x41ED);
            put_u32(at, 4, self.block_size as u32);
            put_u16(at, 26, 2);
            put_u32(at, 28, (self.block_size / SECTOR) as u32);
            put_u32(at, 40, root);
        });
        change(u64::from(root) * block_size, &|at| {
            put_u32(at, 0, 2);
            at[4..9].copy_from_slice(&[12, 0, 1, 2, b'.']);
            put_u32(at, 12, 2);
            put_u16(at, 16, (self.block_size - 12) as u16);
            at[18..22].copy_from_slice(b"\x02\x02..");
        });
    }

    fn small_disk(self) -> TestDisk {
        let disk = TestDisk::new(self.blocks as usize * self.block_size / SECTOR);
        self.format(&disk);
        disk
    }
}

fn path(rng: &mut Rng) -> String {
    let directory = DIRECTORIES[rng.below(6)];
    format!("{directory}{}", NAMES[rng.below(12)])
}

fn content() -> Vec<u8> {
    (0..600_000).map(|i| (i * 7 + (i >> 8) + 1) as u8).collect()
}

fn show<T>(fold: &mut Fold, result: Result<T>, show: impl FnOnce(&mut Fold, T)) -> Option<Error> {
    match result {
        Ok(value) => {
            show(fold, value);
            None
        }
        Err(error) => {
            fold.number(-1);
            Some(error)
        }
    }
}

fn show_file(fold: &mut Fold, volume: &Volume<impl Disk>, path: &str, offset: u64, room: usize) -> Option<Error> {
    let mut out = std::vec![0; room];
    let result = volume.find(path.as_bytes()).and_then(|file| volume.read_file(&file, offset, &mut out));
    show(fold, result, |fold, len| {
        fold.number(len as i64);
        if len != 0 {
            fold.bytes(&out[..len]);
        }
    })
}

fn show_node(fold: &mut Fold, volume: &Volume<impl Disk>, path: &str) -> Option<Error> {
    show(fold, volume.find(path.as_bytes()), |fold, node| {
        let Node { number, inode } = node;
        fold.number(0);
        fold.number(inode.size() as i64);
        fold.number(inode.is_directory());
        fold.number(number.get());
        fold.number(inode.time_modified().seconds);
        fold.number(inode.links());
        fold.number(inode.mode());
    })
}

fn show_list(fold: &mut Fold, volume: &Volume<impl Disk>, path: &str) -> Option<Error> {
    let mut entries = Vec::new();
    let result = volume.find(path.as_bytes()).and_then(|directory| {
        volume.list(&directory, |name, node| {
            let size = if node.inode.is_directory() { 0 } else { node.inode.size() };
            entries.push((name.to_vec(), node.inode.is_directory(), size));
            entries.len() < MOST_SHOWN
        })
    });
    show(fold, result, |fold, ()| {
        fold.number(entries.len() as i64);
        for (name, is_directory, size) in &entries {
            fold.bytes(name);
            fold.number(*is_directory);
            fold.number(*size as i64);
        }
    })
}

fn show_runs(fold: &mut Fold, volume: &Volume<impl Disk>, path: &str) -> Option<Error> {
    let mut runs = Vec::new();
    let result = volume.find(path.as_bytes()).and_then(|file| {
        volume.list_runs(&file, |run| {
            runs.push(run);
            runs.len() < MOST_SHOWN
        })
    });
    show(fold, result, |fold, ()| {
        fold.number(runs.len() as i64);
        for Run { offset_in_file, offset_on_disk, bytes } in &runs {
            [offset_in_file, offset_on_disk, bytes].into_iter().for_each(|&number| fold.number(number as i64));
        }
    })
}

fn change(rng: &mut Rng, volume: &Volume<impl Disk>, kind: usize, path: &str, content: &[u8]) -> Result<i64> {
    let (name, now) = (path.as_bytes(), NOW);
    let done = |result: Result<()>| result.map(|()| 0);
    let is_simple = || match volume.find(name) {
        Ok(node) if node.inode.has_extents() => {
            let map = node.inode.map();
            u16_at(map, 2) == 0 || u16_at(map, 2) == 1 && u32_at(map, 12) == 0
        }
        _ => true,
    };
    match kind {
        0..4 => {
            let limit = if rng.below(8) == 0 { 12 * volume.block_size as u32 } else { 3000 };
            let len = rng.below(limit);
            volume.write_file(name, &content[..len], now).map(|()| len as i64)
        }
        4..7 => {
            let start = [0, 5000, 20_000, 300_000][rng.below(4)];
            let offset = start + rng.below(5000) as u64;
            let len = rng.below(9000);
            volume.write_at(name, offset, &content[9..9 + len], now).map(|()| len as i64)
        }
        7..9 => done(volume.remove(name, now)),
        9 => done(volume.make_directory(name, now)),
        10 => done(volume.make_symlink(name, self::path(rng).as_bytes(), now)),
        11 => done(volume.link(name, self::path(rng).as_bytes(), now)),
        12 | 13 => done(volume.rename(name, self::path(rng).as_bytes(), true, now)),
        14 => {
            let other = self::path(rng);
            done(match rng.below(2) {
                0 => volume.rename(name, other.as_bytes(), false, now),
                _ => volume.exchange(name, other.as_bytes(), now),
            })
        }
        15 => {
            let size = rng.below(20_000) as u64;
            if is_simple() { done(volume.resize(name, size, now)) } else { Err(Error::Unsupported) }
        }
        16 => {
            let [offset, len] = [rng.below(20), 1 + rng.below(12)].map(|blocks| (blocks * volume.block_size) as u64);
            if is_simple() { volume.punch(name, offset, len).map(i64::from) } else { Err(Error::Unsupported) }
        }
        17 => done(volume.change_inode(name, now, |inode| {
            inode.set_time_read(Time::at_second(5));
            inode.set_time_modified(Time { seconds: -6, ns: 7 });
            inode.set_permissions(0o751);
            inode.set_user(7);
        })),
        18 | 19 => {
            let attribute = ATTRIBUTES[rng.below(4)];
            let len = rng.below(150);
            volume.set_attribute(name, attribute, &content[..len]).map(|()| len as i64)
        }
        _ => done(volume.remove_attribute(name, ATTRIBUTES[rng.below(4)])),
    }
}

fn look(rng: &mut Rng, fold: &mut Fold, volume: &Volume<impl Disk>, kind: usize, path: &str) {
    let name = path.as_bytes();
    match kind {
        0 => {
            let offset = rng.below(12_000) as u64;
            show_file(fold, volume, path, offset, rng.below(20_000));
        }
        1 => _ = show_node(fold, volume, path),
        2 => {
            let link = volume.find_link(name);
            let target = link.as_ref().map_err(|&error| error).and_then(|link| volume.target(&link.inode));
            show(fold, target, |fold, target| {
                fold.number(target.len() as i64);
                fold.bytes(&target);
            });
        }
        3 => _ = show_list(fold, volume, DIRECTORIES[rng.below(6)]),
        4 => _ = show_runs(fold, volume, path),
        5 => {
            let mut names = Vec::new();
            let listed = volume.find(name).and_then(|node| volume.list_attributes(&node, |part| names.extend(part)));
            show(fold, listed, |fold, ()| {
                fold.number(names.len() as i64);
                if !names.is_empty() {
                    fold.bytes(&names);
                }
            });
        }
        6 => {
            let (from, wants_hole) = (rng.below(20_000) as u64, rng.below(2) == 1);
            let found = volume.find(name).and_then(|file| volume.seek(&file, from, wants_hole));
            fold.number(found.ok().flatten().map_or(-1, |found| found as i64));
        }
        _ => {
            let attribute = ATTRIBUTES[rng.below(4)];
            let value = volume.find(name).and_then(|node| volume.attribute(&node, attribute, <[u8]>::to_vec));
            show(fold, value, |fold, value| {
                fold.number(value.len() as i64);
                if !value.is_empty() {
                    fold.bytes(&value);
                }
            });
        }
    }
}

fn change_much(recording: &mut Recording, rng: &mut Rng, content: &[u8], round: usize, known: &'static dyn KnownNames) {
    let shape = Shape {
        block_size: 1024 << (round % 3),
        inode_size: 128 << (round % 2),
        has_extents: round % 4 > 1,
        blocks: 1500,
        blocks_per_group: 512,
        inodes_per_group: 64,
        full_groups: 0,
    };
    let disk = shape.small_disk();
    let volume = Volume::open(&disk, 0).unwrap().keep_open_files(round as u32, |_, _| false).remember_names(known);
    let mut fold = Fold::default();
    for step in 0..400 {
        let kind = rng.below(30);
        let path = path(rng);
        if kind < 21 {
            fold.number(change(rng, &volume, kind, &path, content).unwrap_or(-1));
        } else {
            look(rng, &mut fold, &volume, (kind - 21) & 7, &path);
        }
        if step % 20 == 19 {
            fold.bytes(&disk.data.borrow());
            recording.check_fold(&format!("round {round} step {step}"), &mut fold);
        }
    }
}

fn use_the_end(recording: &mut Recording, content: &[u8]) {
    let shape = Shape {
        block_size: 4096,
        inode_size: 256,
        has_extents: false,
        blocks: 1_200_000,
        blocks_per_group: 32_768,
        inodes_per_group: 1024,
        full_groups: 33,
    };
    let disk = SparseDisk::default();
    shape.format(&disk);
    let volume = Volume::open(&disk, 0).unwrap();
    let mut fold = Fold::default();
    for i in 0..40 {
        let path = format!("file{i}");
        let written = volume.write_file(path.as_bytes(), &content[i..i + 1000 * i], NOW);
        fold.number(written.map_or(-1, |()| 1000 * i as i64));
        let written = volume.write_at(path.as_bytes(), 5_000_000, &content[..9000], NOW);
        fold.number(written.map_or(-1, |()| 9000));
    }
    for result in [volume.remove(b"file3", NOW), volume.make_directory(b"directory", NOW)] {
        fold.number(result.map_or(-1, |()| 0));
    }
    for i in 0..40 {
        let path = format!("file{i}");
        show_runs(&mut fold, &volume, &path);
        show_file(&mut fold, &volume, &path, 0, 50_000);
        show_file(&mut fold, &volume, &path, 4_999_000, 50_000);
    }
    show_list(&mut fold, &volume, "");
    recording.check_fold("above 4 GiB", &mut fold);
    let file = volume.find(b"file9").unwrap();
    let is_above = |run: Run| {
        assert!(run.offset_on_disk > 1 << 32);
        true
    };
    volume.list_runs(&file, is_above).unwrap();
}

#[test]
fn changes_leave_the_recorded_disk() {
    static REMEMBERED: Remembered = Remembered(Mutex::new(BTreeMap::new()));
    for known in [&known::Nothing as &dyn KnownNames, &REMEMBERED] {
        let mut recording = Recording::open("ext2_changes");
        let (content, mut rng) = (content(), Rng::new(43));
        (0..12).for_each(|round| change_much(&mut recording, &mut rng, &content, round, known));
        use_the_end(&mut recording, &content);
        recording.finish();
    }
    assert!(REMEMBERED.0.lock().unwrap().len() > 100);
}

struct Counted<'a> {
    disk: &'a SparseDisk,
    reads: Cell<usize>,
}

impl Disk for Counted<'_> {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        self.reads.set(self.reads.get() + 1);
        self.disk.read(first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        self.disk.write(first, data)
    }
}

#[test]
fn full_groups_are_looked_at_only_once() {
    const FULL: u32 = 60;
    let shape = Shape {
        block_size: 4096,
        inode_size: 256,
        has_extents: false,
        blocks: 2_200_000,
        blocks_per_group: 32_768,
        inodes_per_group: 1024,
        full_groups: FULL,
    };
    let disk = SparseDisk::default();
    shape.format(&disk);
    let counted = Counted { disk: &disk, reads: Cell::new(0) };
    let volume = Volume::open(&counted, 0).unwrap();
    let reads_for = |name: &[u8]| {
        let before = counted.reads.get();
        volume.write_file(name, &[1; 5000], NOW).unwrap();
        counted.reads.get() - before
    };
    let (first, second) = (reads_for(b"first"), reads_for(b"second"));
    assert!(first > FULL as usize && second < FULL as usize, "{first} reads, and then {second}");
    volume.remove(b"first", NOW).unwrap();
    let place = |name: &[u8]| volume.find(name).unwrap().number;
    let second = place(b"second");
    volume.write_file(b"third", &[1; 5000], NOW).unwrap();
    assert!(place(b"third").get() < second.get(), "what was given back is used first");
}

/// Where the C carried on with what it could not read, an error may take the place of its answer.
#[test]
fn damaged_volumes_read_as_in_the_c_or_not_at_all() {
    const LOOKS: usize = 10;
    let mut recording = Recording::open("ext2_damage");
    let (content, mut rng) = (content(), Rng::new(44));
    let mut refused = 0;
    for image in 0..150 {
        let shape = Shape {
            block_size: 1024 << (image % 3),
            inode_size: 256,
            has_extents: image % 2 == 1,
            blocks: 600,
            blocks_per_group: 256,
            inodes_per_group: 32,
            full_groups: 0,
        };
        let disk = shape.small_disk();
        let volume = Volume::open(&disk, 0).unwrap();
        volume.make_directory(b"sub", NOW).unwrap();
        volume.make_directory(b"sub/deep", NOW).unwrap();
        volume.make_symlink(b"link", b"sub/deep", NOW).unwrap();
        volume.write_file(b"a", &content[..9000], NOW).unwrap();
        volume.write_file(b"sub/b.txt", &content[..3000], NOW).unwrap();
        volume.write_at(b"sub/b.txt", 20_000, &content[..3000], NOW).unwrap();
        volume.write_file(b"sub/deep/c", &content[..5], NOW).unwrap();
        volume.write_file(b"sub/deep/e1", &content[..2000], NOW).unwrap();
        for i in 0..1 + rng.below(30) {
            let block_size = shape.block_size as u32;
            let areas = [1024 + rng.below(100), shape.block_size * 2 + rng.below(96), rng.below(block_size * 40)];
            if i % 3 != 0 || rng.below(4) == 0 {
                disk.data.borrow_mut()[areas[i % 3]] ^= 1 << rng.below(8);
            }
        }
        let volume = Volume::open(&disk, 0);
        // The C did not look at the upper half of a size, where some of the damage is.
        let is_beyond_the_c = |volume: &Volume<&TestDisk>, path: &str| {
            volume.find(path.as_bytes()).is_ok_and(|node| node.inode.size() > u32::MAX.into())
        };
        const FILES: [&str; 4] = ["a", "sub/b.txt", "/sub/deep/c", "link/e1"];
        let has_large = volume.as_ref().is_ok_and(|volume| FILES.iter().any(|path| is_beyond_the_c(volume, path)));
        let mut check = |name: &str, look: &dyn Fn(&mut Fold, &Volume<&TestDisk>) -> Option<Error>| {
            let mut fold = Fold::default();
            let error = match &volume {
                Ok(volume) => look(&mut fold, volume),
                Err(error) => {
                    fold.number(-1);
                    Some(*error)
                }
            };
            let recorded = recording.read(&format!("image {image} {name}"));
            let is_same = recorded == fold.value().to_le_bytes();
            let is_refused = volume.is_err() || error.is_some_and(Error::is_of_the_disk);
            assert!(is_same || is_refused || has_large, "image {image} {name}: {error:?}");
            refused += usize::from(!is_same);
        };
        for (i, path) in FILES.into_iter().enumerate() {
            check(&format!("file {i}"), &|fold, volume| show_file(fold, volume, path, 0, 40_000));
            check(&format!("stat {i}"), &|fold, volume| show_node(fold, volume, path));
        }
        check("list", &|fold, volume| show_list(fold, volume, "sub"));
        check("runs", &|fold, volume| show_runs(fold, volume, "a"));
    }
    recording.finish();
    assert!(refused * 20 < 150 * LOOKS, "{refused} answers of the C are missing");
}

struct OnceWrong {
    disk: TestDisk,
    sector: u64,
}

impl Disk for OnceWrong {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        self.disk.read(first, out)?;
        for (sector, _) in out.chunks_mut(SECTOR).zip(first..).filter(|(_, at)| *at == self.sector) {
            sector.fill(0xA5);
        }
        Some(())
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        self.disk.write(first, data)
    }

    fn read_again(&self, first: u64, out: &mut [u8]) -> Option<()> {
        self.disk.read(first, out)
    }
}

const SMALL: Shape = Shape {
    block_size: 1024,
    inode_size: 256,
    has_extents: false,
    blocks: 600,
    blocks_per_group: 256,
    inodes_per_group: 32,
    full_groups: 0,
};

#[test]
fn wrong_descriptors_are_read_again_and_never_written_back() {
    const DESCRIPTORS: u64 = 4;
    let expected = SMALL.small_disk();
    Volume::open(&expected, 0).unwrap().write_file(b"a", b"content", NOW).unwrap();
    let disk = OnceWrong { disk: SMALL.small_disk(), sector: DESCRIPTORS };
    Volume::open(&disk, 0).unwrap().write_file(b"a", b"content", NOW).unwrap();
    assert!(disk.disk.data == expected.data);
}

#[test]
fn a_shared_attribute_block_stays_with_its_other_users() {
    let disk = SMALL.small_disk();
    let volume = Volume::open(&disk, 0).unwrap();
    let value = [7; 190];
    for name in [b"a", b"b"] {
        volume.write_file(name, b"content", NOW).unwrap();
    }
    volume.set_attribute(b"a", b"user.x", &value).unwrap();
    let first = volume.find(b"a").unwrap().inode;
    let shared = volume.block_at(first.attribute_block()).unwrap().unwrap();
    let mut second = volume.find(b"b").unwrap();
    second.inode.set_attribute_block(Some(shared));
    second.inode.add_blocks(&volume, 1);
    volume.write_inode(second.number, &second.inode).unwrap();
    let mut header = volume.read_sector(volume.sector_of(shared)).unwrap();
    put_u32(&mut header, 4, 2);
    volume.write_sectors(volume.sector_of(shared), &header).unwrap();

    let read = |name: &[u8]| volume.attribute(&volume.find(name).unwrap(), b"user.x", <[u8]>::to_vec);
    volume.set_attribute(b"b", b"user.x", &[8; 180]).unwrap();
    assert_eq!((read(b"a").unwrap(), read(b"b").unwrap()), (value.to_vec(), std::vec![8; 180]));
    volume.remove(b"b", NOW).unwrap();
    assert_eq!(read(b"a").unwrap(), value);
    assert_eq!(u32_at(&volume.read_sector(volume.sector_of(shared)).unwrap(), 4), 1);
}

#[test]
fn a_file_can_be_larger_than_four_gigabytes() {
    const GB: u64 = 1 << 30;
    const FEATURES: usize = 100;
    let shape = Shape {
        block_size: 4096,
        inode_size: 256,
        has_extents: false,
        blocks: 4096,
        blocks_per_group: 32768,
        inodes_per_group: 128,
        full_groups: 0,
    };
    let disk = SparseDisk::default();
    shape.format(&disk);
    let volume = Volume::open(disk, 0).unwrap();
    let features = |volume: &Volume<SparseDisk>| u32_at(&volume.disk.sector(SUPERBLOCK).unwrap(), FEATURES);
    let size = |volume: &Volume<SparseDisk>| volume.find(b"/large").unwrap().inode.size();
    volume.write_file(b"/large", b"start", NOW).unwrap();
    let before = features(&volume);
    volume.resize(b"/large", 5 * GB, NOW).unwrap();
    assert_eq!((size(&volume), features(&volume)), (5 * GB, before | 2), "the volume says that it has large files");
    volume.write_at(b"/large", 6 * GB - 2, b"end", NOW).unwrap();
    assert_eq!(size(&volume), 6 * GB + 1);
    let mut out = [0; 8];
    let file = volume.find(b"/large").unwrap();
    assert_eq!(volume.read_file(&file, 6 * GB - 4, &mut out), Ok(5));
    assert_eq!(&out[..5], b"\0\0end");
    assert_eq!(volume.read_file(&file, 0, &mut out).map(|_| out), Ok(*b"start\0\0\0"));
    volume.resize(b"/large", 3, NOW).unwrap();
    assert_eq!(size(&volume), 3);
    let largest = (u64::from(u32::MAX)) * SECTOR as u64;
    assert_eq!(volume.resize(b"/large", largest + 1, NOW), Err(Error::TooLarge));
}

#[test]
fn times_are_kept_as_well_as_the_volume_can() {
    let times = [
        Time { seconds: 1_700_000_000, ns: 999_999_999 },
        Time { seconds: -7, ns: 5 },
        Time { seconds: 5_000_000_000, ns: 0 },
        Time { seconds: 15_032_385_535, ns: 1 },
    ];
    for inode_size in [128, 256] {
        let disk = Shape { inode_size, ..SMALL }.small_disk();
        let volume = Volume::open(&disk, 0).unwrap();
        volume.write_file(b"a", b"content", NOW).unwrap();
        for time in times {
            volume.change_inode(b"a", NOW, |inode| inode.set_time_modified(time)).unwrap();
            let kept = volume.find(b"a").unwrap().inode.time_modified();
            let low = i64::from((time.seconds as u32).cast_signed());
            assert_eq!(kept, if inode_size == 256 { time } else { Time { seconds: low, ns: 0 } });
        }
    }
}

#[test]
fn a_new_name_leaves_the_time_of_the_content_alone() {
    const LATER: Time = Time { seconds: NOW.seconds, ns: NOW.ns + 1 };
    let disk = SMALL.small_disk();
    let volume = Volume::open(&disk, 0).unwrap();
    let times = |name: &[u8]| volume.find(name).map(|node| (node.inode.time_modified(), node.inode.time_changed()));
    volume.make_directory(b"sub", NOW).unwrap();
    volume.write_file(b"a", b"content", NOW).unwrap();
    volume.link(b"a", b"b", LATER).unwrap();
    assert_eq!(times(b"a"), Ok((NOW, LATER)));
    volume.rename(b"a", b"sub/c", true, LATER).unwrap();
    assert_eq!([times(b"sub/c"), times(b"sub")], [Ok((NOW, LATER)), Ok((LATER, LATER))]);
}

#[test]
fn a_directory_takes_the_place_of_an_empty_one() {
    let disk = SMALL.small_disk();
    let volume = Volume::open(&disk, 0).unwrap();
    for name in [&b"full"[..], b"full/deep", b"empty", b"other"] {
        volume.make_directory(name, NOW).unwrap();
    }
    volume.write_file(b"file", b"content", NOW).unwrap();
    let rename = |from: &[u8], to: &[u8]| volume.rename(from, to, true, NOW);
    assert_eq!(rename(b"empty", b"full"), Err(Error::NotEmpty));
    assert_eq!(rename(b"empty", b"file"), Err(Error::NotDirectory));
    assert_eq!(rename(b"file", b"empty"), Err(Error::IsDirectory));
    assert_eq!(rename(b"full", b"full/deep/x"), Err(Error::IntoItself));
    let links = |name: &[u8]| volume.find(name).unwrap().inode.links();
    assert_eq!((links(b"/"), rename(b"full", b"empty"), links(b"/")), (5, Ok(()), 4));
    assert_eq!((rename(b"empty/deep", b"other"), links(b"empty"), links(b"/")), (Ok(()), 2, 4));
    assert!(volume.find(b"other").unwrap().inode.is_directory() && volume.find(b"full").is_err());
}
