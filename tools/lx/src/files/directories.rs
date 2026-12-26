use std::collections::BTreeSet;
use std::ffi::{CString, c_char, c_int, c_uint};
use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, symlink};
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::linux::Ending::Exit;
use crate::linux::{in_child, result};
use crate::report::Report;

pub fn lxfileio(_: &[String]) -> i32 {
    let mut report = Report::new("LXFILEIO");
    let path = "/tmp/lxio.txt";
    let text: String = (0..200).map(|line| format!("line {line}\n")).collect();
    fs::write(path, &text).expect(path);
    report.check_eq(fs::read_to_string(path).ok(), Some(text.clone()), "200 lines read back");
    report.check_eq(
        fs::metadata(path).ok().map(|data| data.len()),
        Some(text.len() as u64),
        "...and stat has their size",
    );
    let mut first = fs::File::create(path).expect(path);
    let mut second = first.try_clone().expect("dup");
    first.write_all(b"AAAA").and_then(|()| second.write_all(b"BBBB")).expect(path);
    let child = in_child(|| i32::from(first.write_all(b"CCCC").is_err()));
    report.check_eq(child.wait(), Exit(0), "a child writes to a file of its parent");
    second.write_all(b"DDDD").expect(path);
    let append = || fs::OpenOptions::new().append(true).open(path).expect(path);
    let mut both = [append(), append()];
    both[0].write_all(b"EE").and_then(|()| both[1].write_all(b"FF")).expect(path);
    let found = fs::read_to_string(path).ok();
    report.check_eq(
        found.as_deref(),
        Some("AAAABBBBCCCCDDDDEEFF"),
        "dup and fork share one offset, O_APPEND goes to the end",
    );
    fs::remove_file(path).expect(path);
    delete_while_reading(&mut report);
    report.finish()
}

fn delete_while_reading(report: &mut Report) {
    const FILES: usize = 300;
    let folder = Path::new("/tmp/lxio-rmr");
    fs::create_dir_all(folder).expect("mkdir");
    (0..FILES).for_each(|number| fs::write(folder.join(format!("f{number:03}")), "").expect("a file"));
    let entries = fs::read_dir(folder).expect("getdents64").flatten();
    let removed = entries.filter(|entry| fs::remove_file(entry.path()).is_ok()).count();
    report.check_eq(removed, FILES, "a directory read while its files are deleted gives every file");
    report.check(fs::remove_dir(folder).is_ok(), "...and is empty then");
}

unsafe extern "C" {
    fn statx(folder: c_int, path: *const c_char, flags: c_int, mask: c_uint, out: *mut [u32; 64]) -> c_int;
    #[link_name = "gnu_dev_makedev"]
    fn makedev(major: c_uint, minor: c_uint) -> u64;
}

const HERE: c_int = -100;
const NO_FOLLOW: c_int = 0x100;

fn extended_status(path: &str, flags: c_int) -> Result<[u32; 64], i32> {
    const BASIC: c_uint = 0x7FF;
    let path = CString::new(path).expect("a path without a zero");
    let mut out = [0; 64];
    // SAFETY: the structure has 256 bytes, and the path ends with a zero.
    result(unsafe { statx(HERE, path.as_ptr(), flags, BASIC, &mut out) }).map(|_| out)
}

fn check_root(report: &mut Report) {
    let root = fs::metadata("/").expect("stat");
    report
        .check(root.is_dir() && root.mode() & 0o777 == 0o755 && root.nlink() > 0 && root.ino() > 0, "stat of the root");
    let extended = extended_status("/", 0).expect("statx");
    // SAFETY: always sound.
    let device = unsafe { makedev(extended[34], extended[35]) };
    let inode = u64::from(extended[8]) | u64::from(extended[9]) << 32;
    report.check_eq((device, inode), (root.dev(), root.ino()), "statx names the same device and inode");
    report.check(fs::read_dir("/").is_ok_and(|entries| entries.count() > 0), "the root can be read");
    report.check_eq(fs::canonicalize("/tmp/..").ok().as_deref(), Some(Path::new("/")), "realpath");
    const O_PATH: i32 = 0o10_000_000;
    let place = fs::OpenOptions::new().read(true).custom_flags(O_PATH).open("/").expect("O_PATH");
    let link = fs::read_link(format!("/proc/self/fd/{}", place.as_raw_fd()));
    report.check_eq(link.ok().as_deref(), Some(Path::new("/")), "/proc/self/fd names a directory opened with O_PATH");
    report.check(place.metadata().is_ok_and(|data| data.is_dir()), "...and fstat knows it");
    std::env::set_current_dir("/").expect("chdir");
    let folders = [std::env::current_dir().ok(), fs::read_link("/proc/self/cwd").ok()];
    report.check(
        folders.iter().all(|folder| folder.as_deref() == Some(Path::new("/"))),
        "getcwd and /proc/self/cwd after chdir",
    );
    report.check(fs::read_link("/proc/self/exe").is_ok_and(|path| path.is_file()), "/proc/self/exe is the program");
}

fn check_links(report: &mut Report) {
    let target = "/tmp/lxcwd-target";
    let [link, to_folder, hard] = ["/tmp/lxcwd-link", "/tmp/lxcwd-folder", "/tmp/lxcwd-hard"];
    [link, to_folder, hard].iter().for_each(|path| _ = fs::remove_file(path));
    fs::write(target, "target").expect(target);
    symlink(target, link).and_then(|()| symlink("/etc", to_folder)).expect("symlink");
    report.check(fs::read_link(link).is_ok_and(|path| path == Path::new(target)), "readlink");
    report.check_eq(fs::read_to_string(link).ok().as_deref(), Some("target"), "open follows a link");
    let itself = fs::symlink_metadata(link).expect("lstat");
    report.check(itself.is_symlink() && itself.len() == target.len() as u64, "lstat is about the link itself");
    let followed = [fs::metadata(link), fs::metadata(to_folder)].map(|data| data.expect("stat"));
    report.check(followed[0].is_file() && followed[1].is_dir(), "stat is about its target");
    let mode = extended_status(to_folder, NO_FOLLOW).expect("statx")[7] & 0xF000;
    report.check_eq(mode, 0xA000, "statx with AT_SYMLINK_NOFOLLOW is about the link");
    fs::hard_link(target, hard).expect("link");
    let inodes = [target, hard].map(|path| fs::metadata(path).expect("stat").ino());
    report.check_eq(inodes[0], inodes[1], "a hard link has the inode of its file");
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let file = fs::File::options().write(true).open(target).expect(target);
    file.set_modified(time).expect("utimensat");
    report.check_eq(
        fs::metadata(target).and_then(|data| data.modified()).ok(),
        Some(time),
        "a time that was set reads back",
    );
    [target, link, to_folder, hard].iter().for_each(|path| fs::remove_file(path).expect("unlink"));
}

pub fn lxcwd(_: &[String]) -> i32 {
    let mut report = Report::new("LXCWD");
    check_root(&mut report);
    let deep = Path::new("/tmp/lxcwd/projects/-/memory");
    let is_there = fs::create_dir_all(deep).is_ok() && fs::write(deep.join("f"), "ok\n").is_ok();
    report.check(is_there && deep.join("f").is_file(), "a file four new directories deep");
    report.check(fs::remove_dir_all("/tmp/lxcwd").is_ok() && !Path::new("/tmp/lxcwd").exists(), "...goes with them");
    check_links(&mut report);
    report.finish()
}

/// Names of 31 bytes and more were once cut in the listing.
pub fn lxlongname(_: &[String]) -> i32 {
    let mut report = Report::new("LXLONGNAME");
    let folder = Path::new("/tmp/lxlongname");
    fs::create_dir_all(folder).expect("mkdir");
    let letter = |at: usize| char::from(b'a' + (at % 26) as u8);
    let names: BTreeSet<String> = [31, 32, 40, 72, 120, 200, 240, 255]
        .iter()
        .map(|&len| (0..len).map(|at| letter(len * 7 + at)).collect())
        .collect();
    names.iter().for_each(|name| fs::write(folder.join(name), "x").expect("a file with a long name"));
    let entries = fs::read_dir(folder).expect("getdents64").flatten();
    let found: BTreeSet<String> = entries.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
    report.check(found == names, "the listing gives names of up to 255 bytes as they are");
    report.check(
        found.iter().all(|name| fs::read(folder.join(name)).is_ok_and(|bytes| bytes == b"x")),
        "...and each opens",
    );
    fs::remove_dir_all(folder).expect("rmdir");
    report.finish()
}
