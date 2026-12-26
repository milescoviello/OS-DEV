use std::fs::{File, Permissions};
use std::io::{Read, Write, pipe};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt};

use super::{FILE, FOLDER};
use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::memory::PAGE;
use crate::report::Report;

unsafe extern "C" {
    fn pread(file: i32, to: *mut u8, len: usize, offset: i64) -> isize;
}

fn read_to(file: &File, map: &Map, offset: usize) -> Result<usize, i32> {
    // SAFETY: the kernel writes three bytes into the mapping, or refuses.
    let len = unsafe { pread(file.as_raw_fd(), map.place(offset), 3, 0) };
    usize::try_from(len).map_err(|_| last_error())
}

fn text(map: &Map, offset: usize) -> [u8; 3] {
    map.get(offset)
}

fn check_protection(report: &mut Report) {
    std::fs::write(FILE, "new").expect(FILE);
    let file = File::open(FILE).expect(FILE);
    let map = Map::anonymous(2 * PAGE);
    map.set(0, *b"old");
    let (mut waits, mut goes) = pipe().expect("a pipe");
    let child = in_child(|| i32::from(waits.read_exact(&mut [0]).is_err() || text(&map, 0) != *b"old"));
    report.check_eq(
        (read_to(&file, &map, 0), text(&map, 0)),
        (Ok(3), *b"new"),
        "a call writes to a page a child shares",
    );
    goes.write_all(b"g").expect("the child waits");
    report.check_eq(child.wait(), Exit(0), "...and the child keeps its own copy");
    map.protect(0, PAGE, READ).expect("mprotect");
    let refused = [read_to(&file, &map, 0), read_to(&file, &map, PAGE - 1)];
    report.check_eq(refused, [Err(EFAULT); 2], "a call does not write to a page for reading, not even at its end");
    report.check_eq((text(&map, 0), map.get::<u8>(PAGE)), (*b"new", 0), "...and leaves both pages alone");
}

fn check_fixed(report: &mut Report) {
    const KEEP: i32 = 0x10_0000;
    let file = File::from(memory_file("fixed", 0).expect("memfd_create"));
    file.set_len(2 * PAGE as u64).and_then(|()| file.write_all_at(b"second", PAGE as u64)).expect("a memory file");
    let area = Map::anonymous(4 * PAGE);
    area.set(0, *b"one");
    area.set(3 * PAGE, *b"end");
    let place = area.address() + PAGE;
    let map = Map::at(place, PAGE, READ | WRITE, SHARED | FIXED, Some((file.as_fd(), PAGE))).expect("MAP_FIXED");
    report.check_eq((map.address(), text(&map, 0)), (place, *b"sec"), "a memory file goes to a fixed address");
    map.set(0, *b"new");
    let mut bytes = [0; 6];
    file.read_exact_at(&mut bytes, PAGE as u64).expect("pread");
    report.check_eq(&bytes, b"newond", "...and shares its memory there");
    report.check_eq([text(&area, 0), text(&area, 3 * PAGE)], [*b"one", *b"end"], "the pages around it stay");
    let again = || Map::at(place, PAGE, READ, SHARED | KEEP, Some((file.as_fd(), 0)));
    report.check_eq((again().err(), text(&map, 0)), (Some(EEXIST), *b"new"), "MAP_FIXED_NOREPLACE keeps what is there");
    drop(map);
    report.check_eq(again().map(Map::forget), Ok(place), "...and takes the place when it is free");
}

unsafe extern "C" {
    fn umask(mask: u32) -> u32;
}

fn check_permissions(report: &mut Report) {
    let of = |name: &str| std::fs::metadata(name).expect(name).permissions().mode() & 0o7777;
    let (file, directory) = (format!("{FOLDER}/permitted"), format!("{FOLDER}/private"));
    // SAFETY: this only changes which permissions new files get.
    let before = unsafe { umask(0o77) };
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o755).open(&file).expect("a file");
    std::fs::create_dir(&directory).expect("a folder");
    // SAFETY: as above.
    let own = unsafe { umask(before) };
    report.check_eq((before, own), (0o22, 0o77), "umask answers with the last one");
    report.check_eq((of(&file), of(&directory)), (0o700, 0o700), "...which a new file and a new folder keep to");
    std::fs::set_permissions(&file, Permissions::from_mode(0o4751)).expect("chmod");
    report.check_eq(of(&file), 0o4751, "chmod changes the permissions");
    let error = std::fs::set_permissions(format!("{FOLDER}/none"), Permissions::from_mode(0o600)).err();
    report.check_eq(error.and_then(|error| error.raw_os_error()), Some(ENOENT), "...of a file that exists");
}

pub fn check(report: &mut Report) {
    check_permissions(report);
    check_protection(report);
    check_fixed(report);
}
