use std::ffi::{c_char, c_int};
use std::fs::File;
use std::io::{Read, Write, pipe};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;

use super::{MIB, PAGE};
use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::report::Report;

unsafe extern "C" {
    fn posix_fallocate(file: c_int, offset: i64, len: i64) -> c_int;
    fn shm_open(name: *const c_char, flags: c_int, mode: u32) -> c_int;
    fn shm_unlink(name: *const c_char) -> c_int;
}

const NAME: &std::ffi::CStr = c"/osdev-shm-probe";
const READ_WRITE: i32 = 2;
const CREATE_NEW: i32 = 0xC0;

fn open_shared(flags: i32) -> Result<File, i32> {
    // SAFETY: the name ends with a zero, and nobody else owns the new descriptor.
    unsafe { result(shm_open(NAME.as_ptr(), READ_WRITE | flags, 0o600)).map(|file| File::from_raw_fd(file)) }
}

fn unlink_shared() -> Result<i32, i32> {
    // SAFETY: the name ends with a zero.
    result(unsafe { shm_unlink(NAME.as_ptr()) })
}

pub fn lxanon(_: &[String]) -> i32 {
    const LEN: usize = PAGE;
    let mut report = Report::new("LXANON");
    let file = memory_file("wayland-shm", CLOSE_ON_EXEC | ALLOW_SEALING).expect("memfd_create");
    report.check_eq(add_seals(file.as_fd(), SEAL_SHRINK), Ok(0), "F_ADD_SEALS");
    report.check_eq(seals(file.as_fd()), Ok(SEAL_SHRINK as i32), "F_GET_SEALS reads it back");
    // SAFETY: always sound.
    let answer = unsafe { posix_fallocate(file.as_raw_fd(), 0, LEN as i64) };
    report.check_eq(answer, 0, "posix_fallocate gives a memfd its size");
    let map = Map::shared(file.as_fd(), LEN).expect("a shared mapping");
    map.fill(0xA5);
    report.check(map.holds(0xA5), "...and it can be written");
    let sized = File::from(memory_file("wayland-shm2", CLOSE_ON_EXEC).expect("memfd_create"));
    report.check(sized.set_len(LEN as u64).is_ok(), "ftruncate does, too");
    _ = unlink_shared();
    let shared = open_shared(CREATE_NEW).expect("shm_open");
    report.check_eq(open_shared(CREATE_NEW).err(), Some(EEXIST), "a second O_EXCL create is refused");
    shared.set_len(LEN as u64).expect("ftruncate");
    let map = Map::shared(shared.as_fd(), LEN).expect("a shared mapping");
    map.set(8, 0xC0FF_EE01_u32);
    let child = in_child(|| {
        let Ok(map) = open_shared(0).and_then(|file| Map::shared(file.as_fd(), LEN)) else { return 1 };
        map.set(12, 0xD15E_A5E2_u32);
        if map.get::<u32>(8) == 0xC0FF_EE01 { 0 } else { 2 }
    });
    report.check_eq(child.wait(), Exit(0), "another process opens the /dev/shm file by name and reads it");
    report.check_eq(map.get::<u32>(12), 0xD15E_A5E2, "...and its write arrives here");
    report.check_eq(unlink_shared(), Ok(0), "shm_unlink");
    report.check(open_shared(0).is_err(), "...removes the name");
    report.finish()
}

pub fn lxshcow(_: &[String]) -> i32 {
    const LEN: usize = 64 << 10;
    const LAST: usize = LEN - PAGE;
    let mut report = Report::new("LXSHCOW");
    let file = File::from(memory_file("forked-share", 0).expect("memfd_create"));
    file.set_len(LEN as u64).expect("ftruncate");
    let map = Map::shared(file.as_fd(), LEN).expect("a shared mapping");
    map.fill(0x11);
    let second = Map::shared(file.as_fd(), LEN).expect("a second mapping");
    let (mut from_parent, mut to_child) = pipe().expect("a pipe");
    let byte = |offset: usize| {
        let mut byte = [0];
        file.read_exact_at(&mut byte, offset as u64).expect("pread");
        byte[0]
    };
    let child = in_child(|| {
        if from_parent.read_exact(&mut [0]).is_err() {
            return 1;
        }
        let sees_parent = [map.get::<u8>(0), map.get(LAST)] == [0xAA; 2];
        map.set(PAGE, 0xBB_u8);
        map.set(LAST - PAGE, 0xBB_u8);
        if !sees_parent {
            2
        } else if byte(PAGE) != 0xBB {
            3
        } else {
            0
        }
    });
    map.set(0, 0xAA_u8);
    map.set(LAST, 0xAA_u8);
    to_child.write_all(b"g").expect("the child reads");
    report.check_eq(child.wait(), Exit(0), "a child sees the writes of its parent, and its own reach the file");
    report.check_eq([map.get::<u8>(PAGE), map.get(LAST - PAGE)], [0xBB; 2], "the parent sees the writes of the child");
    report.check_eq([second.get::<u8>(0), second.get(PAGE)], [0xAA, 0xBB], "so does a second mapping");
    report.check_eq([byte(0), byte(PAGE)], [0xAA, 0xBB], "the file holds both");
    report.finish()
}

fn survives(report: &mut Report) {
    const LEN: usize = 64 << 10;
    let file = File::from(memory_file("ownership", 0).expect("memfd_create"));
    file.set_len(LEN as u64).expect("ftruncate");
    Map::shared(file.as_fd(), LEN).expect("a shared mapping").fill(0xA5);
    let other = Map::anonymous(4 * MIB);
    other.fill(0x5A);
    let map = Map::shared(file.as_fd(), LEN).expect("a shared mapping");
    report.check(map.holds(0xA5), "a memfd keeps its bytes after munmap and 4 MiB of new memory");
    drop(file);
    other.fill(0x3C);
    report.check(map.holds(0xA5), "a mapping keeps them after the last close");
}

fn grows(report: &mut Report) {
    const LEN: usize = 64 << 10;
    const OFFSET: usize = 3 * PAGE;
    let file = File::from(memory_file("grown-while-mapped", 0).expect("memfd_create"));
    file.set_len(4 * LEN as u64).expect("ftruncate");
    let at = |offset: usize| {
        let mut byte = [0];
        file.read_exact_at(&mut byte, offset as u64).expect("pread");
        byte[0]
    };
    let whole = Map::shared(file.as_fd(), LEN).expect("a shared mapping");
    let part = Map::new(LEN, READ | WRITE, SHARED, Some((file.as_fd(), OFFSET))).expect("a mapping at an offset");
    part.set(0, 0x5E_u8);
    report.check_eq([at(OFFSET), at(0)], [0x5E, 0], "a mapping at an offset writes there");
    report.check(file.set_len(64 * LEN as u64).is_ok(), "a mapped memfd grows");
    whole.set(LEN - 1, 0x77_u8);
    part.set(0, 0x6F_u8);
    report.check_eq([at(LEN - 1), at(OFFSET)], [0x77, 0x6F], "...and both mappings still belong to it");
    let maps = std::fs::read_to_string("/proc/self/maps").expect("/proc/self/maps");
    let start = format!("{:x}-", part.address());
    let line = maps.lines().find(|line| line.starts_with(&start)).unwrap_or_default();
    let offset = line.split_whitespace().nth(2).and_then(|text| usize::from_str_radix(text, 16).ok());
    report.check_eq(offset, Some(OFFSET), "/proc/self/maps gives the offset of a mapping");
}

/// One picture of a 4K screen has 32 MiB, and a program gets the room for three of them at once.
fn large(report: &mut Report) {
    const LEN: usize = 100 << 20;
    let file = File::from(memory_file("large", 0).expect("memfd_create"));
    file.set_len(LEN as u64).expect("ftruncate to 100 MiB");
    let map = Map::shared(file.as_fd(), LEN).expect("a shared mapping");
    let places = [0, LEN / 2 + 5, LEN - 1];
    places.iter().for_each(|&place| map.set(place, 0x5D_u8));
    let mut found = [0_u8; 3];
    for (byte, &place) in found.iter_mut().zip(&places) {
        file.read_exact_at(core::slice::from_mut(byte), place as u64).expect("pread");
    }
    report.check_eq(found, [0x5D; 3], "a memfd of 100 MiB holds what is written through a mapping");
    drop(map);
    file.set_len(PAGE as u64).and_then(|()| file.set_len(LEN as u64)).expect("ftruncate");
    let mut byte = [1];
    file.read_exact_at(&mut byte, places[1] as u64).expect("pread");
    report.check_eq(byte, [0], "...and reads as zeros after it was cut and has grown again");
}

fn sealed(report: &mut Report) {
    let file: OwnedFd = memory_file("sealed", ALLOW_SEALING).expect("memfd_create");
    let file = File::from(file);
    file.set_len(PAGE as u64).expect("ftruncate");
    let shared = Map::shared(file.as_fd(), PAGE).expect("a shared mapping");
    let private = Map::new(PAGE, READ | WRITE, PRIVATE, Some((file.as_fd(), 0))).expect("a private mapping");
    shared.set(0, 0x11_u8);
    private.set(0, 0x22_u8);
    let mut byte = [0];
    file.read_exact_at(&mut byte, 0).expect("pread");
    report.check_eq([shared.get(0), private.get(0), byte[0]], [0x11, 0x22, 0x11], "a private write stays private");
    drop((shared, private));
    report.check_eq(add_seals(file.as_fd(), SEAL_WRITE), Ok(0), "F_SEAL_WRITE on a memfd nobody maps");
    report.check_eq(Map::shared(file.as_fd(), PAGE).err(), Some(EPERM), "...refuses a writable shared mapping");
    let only_reads = Map::new(PAGE, READ, SHARED, Some((file.as_fd(), 0)));
    report.check(only_reads.is_ok(), "...and allows one for reading");
    let wanted = 0x6F00_0000_0000;
    let place = Map::at(wanted, PAGE, READ, SHARED | FIXED, Some((file.as_fd(), 0))).map(|map| map.address());
    report.check(place.is_err() || place == Ok(wanted), "MAP_FIXED of a memfd lands where it was asked to, or fails");
}

pub fn lxmemfd(_: &[String]) -> i32 {
    let mut report = Report::new("LXMEMFD");
    survives(&mut report);
    grows(&mut report);
    large(&mut report);
    sealed(&mut report);
    report.finish()
}
