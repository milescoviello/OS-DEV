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

/// Editors, compilers and package managers replace and delete files that are still in use.
fn check_files_in_use(report: &mut Report) {
    const NEW: &str = "/tmp/lxcalls/file.new";
    std::fs::write(FILE, vec![b'a'; 3 * PAGE]).expect(FILE);
    let mut file = File::options().read(true).write(true).open(FILE).expect(FILE);
    let map = Map::at(0, 3 * PAGE, READ, PRIVATE, Some((file.as_fd(), 0))).expect("mmap");
    let first: u8 = map.get(0);
    std::fs::write(NEW, "the new file").and_then(|()| std::fs::rename(NEW, FILE)).expect("rename");
    let mut bytes = [0; 3];
    file.read_exact_at(&mut bytes, PAGE as u64).expect("pread");
    report.check_eq((&bytes, first), (b"aaa", b'a'), "a file that another one replaced can still be read");
    report.check_eq(map.get::<u8>(2 * PAGE), b'a', "...and its pages are still mapped");
    report.check_eq(std::fs::read(FILE).expect(FILE), b"the new file", "...while its name leads to the new one");
    file.write_all_at(b"xyz", 5).expect("pwrite");
    file.read_exact_at(&mut bytes, 5).expect("pread");
    let size = file.metadata().map(|status| status.len());
    report.check_eq((&bytes, size.ok()), (b"xyz", Some(3 * PAGE as u64)), "...and it can be written to");

    let mut temporary = File::options().read(true).write(true).create_new(true).open(NEW).expect(NEW);
    std::fs::remove_file(NEW).expect("unlink");
    temporary.write_all(b"without a name").expect("write");
    let mut text = [0; 14];
    temporary.read_exact_at(&mut text, 0).expect("pread");
    report.check_eq(&text, b"without a name", "a file that was deleted while it is open can be used");
    report.check(!std::path::Path::new(NEW).exists(), "...without coming back");
    let links = std::os::unix::fs::MetadataExt::nlink(&temporary.metadata().expect("fstat"));
    report.check_eq(links, 0, "...and has no links");

    std::fs::write(NEW, "first").expect(NEW);
    let mut moved = File::options().append(true).open(NEW).expect(NEW);
    std::fs::rename(NEW, FILE).expect("rename");
    moved.write_all(b" second").expect("write");
    report.check_eq(std::fs::read(FILE).expect(FILE), b"first second", "a write goes to the file under its new name");
    report.check(!std::path::Path::new(NEW).exists(), "...and not to the old one");
    file.flush().expect("flush");
}

fn check_devices(report: &mut Report) {
    const LARGE: usize = 3 << 20;
    let mut bytes = vec![7; LARGE];
    let zeros =
        File::open("/dev/zero").and_then(|mut file| file.read(&mut bytes)).map_err(|error| error.raw_os_error());
    report.check_eq((zeros, bytes.iter().all(|&byte| byte == 0)), (Ok(LARGE), true), "/dev/zero fills a large buffer");
    let mut null = File::options().write(true).open("/dev/null").expect("/dev/null");
    let written: Vec<_> = (0..4).map(|_| null.write(&bytes).map_err(|error| error.raw_os_error())).collect();
    report.check_eq(written, [Ok(LARGE); 4], "/dev/null takes any amount");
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
    fn write(file: i32, data: *const std::ffi::c_void, len: usize) -> isize;
    fn statfs(path: *const std::ffi::c_char, space: *mut [u64; 15]) -> i32;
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

fn check_numbers(report: &mut Report) {
    let child = in_child(|| {
        close(0);
        let first = duplicate(1, None, 0);
        close(0);
        let file = File::open("/dev/null").expect("/dev/null");
        i32::from(first != Ok(0) || file.as_raw_fd() != 0)
    });
    report.check_eq(child.wait(), Exit(0), "a new descriptor has the lowest free number, down to 0");
    let child = in_child(|| {
        close(1);
        let error = std::io::stdout().write_all(b"x\n").and_then(|()| std::io::stdout().flush());
        // SAFETY: one byte is read.
        let written = unsafe { write(1, b"x".as_ptr().cast(), 1) };
        i32::from(error.is_err() || result(written as i32) != Err(EBADF))
    });
    report.check_eq(child.wait(), Exit(0), "a closed output is EBADF");
}

fn check_own_process(report: &mut Report) {
    let id = std::process::id();
    let directory = format!("/proc/{id}");
    report.check(std::fs::metadata(&directory).is_ok_and(|status| status.is_dir()), "/proc has a folder for a process");
    let stat = std::fs::read_to_string(format!("{directory}/stat")).unwrap_or_default();
    report.check(stat.starts_with(&format!("{id} (")), "...whose stat begins with its number");
    let names = |path: &str| std::fs::read_dir(path).map_or(0, |list| list.flatten().count());
    let has = |path: &str, name: &str| {
        std::fs::read_dir(path)
            .is_ok_and(|mut list| list.any(|entry| entry.is_ok_and(|entry| entry.file_name() == name)))
    };
    report.check(has("/proc", &id.to_string()), "...and which is in the list of /proc");
    report.check(names(&directory) > 10, "...with files in it");
}

fn check_space(report: &mut Report) {
    let space = || {
        let mut words = [0_u64; 15];
        // SAFETY: the kernel writes the 120 bytes of the structure.
        result(unsafe { statfs(c"/tmp".as_ptr(), &mut words) }).expect("statfs");
        (words[1] * words[2], words[1] * words[3])
    };
    let (all, before) = space();
    let name = format!("{FOLDER}/large");
    std::fs::write(&name, vec![1; 4 << 20]).expect("4 MiB");
    File::open(&name).and_then(|file| file.sync_all()).expect("fsync");
    let after = space().1;
    std::fs::remove_file(&name).expect("unlink");
    report.check(
        all > before && before > after,
        format_args!("statfs counts what a file takes: {before}, {after} of {all}"),
    );
}

pub fn check(report: &mut Report) {
    check_numbers(report);
    check_own_process(report);
    check_space(report);
    check_permissions(report);
    check_protection(report);
    check_devices(report);
    check_files_in_use(report);
    check_fixed(report);
}
