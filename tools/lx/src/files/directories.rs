use std::collections::BTreeSet;
use std::ffi::{CStr, CString, c_char, c_int, c_uint};
use std::fs;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::linux::Ending::Exit;
use crate::linux::{EACCES, EBADF, EINVAL, ENOENT, ENOTDIR, ENXIO, in_child, last_error, result};
use crate::report::Report;

/// `cp` goes from one part with data to the next in this way.
fn check_holes(report: &mut Report) {
    const TO_DATA: i32 = 3;
    const TO_HOLE: i32 = 4;
    const LEN: i64 = 1 << 20;
    const LARGE: u64 = 5 << 30;
    let file = fs::File::create("/tmp/lxholes").expect("a file");
    file.write_all_at(b"end", LEN as u64 - 3).expect("a write behind a hole");
    let to = |offset: i64, from: i32| {
        // SAFETY: only the place in the file changes.
        let place = unsafe { lseek(file.as_raw_fd(), offset, from) };
        if place < 0 { Err(last_error()) } else { Ok(place) }
    };
    let data = to(0, TO_DATA);
    report.check(data.is_ok_and(|place| place < LEN), format_args!("a file with a hole has data at {data:?}"));
    report.check_eq(to(LEN - 1, TO_HOLE), Ok(LEN), "...a hole at its end");
    report.check_eq([to(LEN, TO_DATA), to(LEN, TO_HOLE)], [Err(ENXIO); 2], "...and nothing behind that");
    report.check_eq([to(0, 9), to(-1, 0)], [Err(EINVAL); 2], "other seeks are refused");
    let open = |path: &str| fs::File::options().read(true).write(true).create(true).truncate(true).open(path);
    let large = open("/root/lxlarge").or_else(|_| open("/lxlarge")).expect("a file on the disk");
    let is_written = large.write_all_at(b"far", LARGE).is_ok();
    let mut far = [0; 3];
    let is_read = large.read_exact_at(&mut far, LARGE).is_ok();
    let len = large.metadata().map_or(0, |data| data.len());
    report.check_eq(
        (is_written, is_read, far, len),
        (true, true, *b"far", LARGE + 3),
        "a file can be larger than 4 GB",
    );
    drop(large);
    fs::remove_file("/root/lxlarge").or_else(|_| fs::remove_file("/lxlarge")).expect("the large file goes");
    fs::remove_file("/tmp/lxholes").ok();
}

pub fn lxfileio(_: &[String]) -> i32 {
    let mut report = Report::new("LXFILEIO");
    check_holes(&mut report);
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
    write_together(&mut report);
    read_together(&mut report);
    report.finish()
}

const WRITERS: usize = 4;
const LINES: usize = 1500;

fn write_together(report: &mut Report) {
    let path = "/tmp/lxio-together";
    for appends in [false, true] {
        let shared = fs::File::create(path).expect(path);
        let children = [0; WRITERS].map(|_| {
            in_child(|| {
                let own = fs::OpenOptions::new().append(true).open(path).expect(path);
                let mut file = if appends { &own } else { &shared };
                let line = |number: usize| format!("{:<1$}|\n", std::process::id(), 10 + number * 7 % 60);
                i32::from(!(0..LINES).all(|number| file.write_all(line(number).as_bytes()).is_ok()))
            })
        });
        let are_done = children.into_iter().all(|child| child.wait() == Exit(0));
        let text = fs::read_to_string(path).expect(path);
        let whole = text.lines().filter(|line| line.ends_with('|') && line.matches('|').count() == 1).count();
        let how = if appends { "with O_APPEND each" } else { "with one offset" };
        let count = WRITERS * LINES;
        report.check_eq((are_done, whole), (true, count), format_args!("{WRITERS} processes write lines {how}"));
    }
    fs::remove_file(path).expect(path);
}

fn read_together(report: &mut Report) {
    let path = "/tmp/lxio-together";
    fs::write(path, vec![b'a'; WRITERS * LINES]).expect(path);
    let mut file = fs::File::open(path).expect(path);
    let children =
        [0; WRITERS].map(|_| in_child(|| i32::from(!(0..LINES).all(|_| (&file).read_exact(&mut [0]).is_ok()))));
    let are_done = children.into_iter().all(|child| child.wait() == Exit(0));
    let left = file.read(&mut [0; 16]).ok();
    report.check_eq((are_done, left), (true, Some(0)), "...and read each byte once");
    fs::remove_file(path).expect(path);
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
    fn openat(folder: c_int, path: *const c_char, flags: c_int) -> c_int;
    fn access(path: *const c_char, how: c_int) -> c_int;
    fn lseek(file: c_int, offset: i64, from: c_int) -> i64;
    fn readlinkat(folder: c_int, path: *const c_char, target: *mut c_char, room: usize) -> isize;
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
    let of_other = in_child(|| {
        let path = format!("/proc/{}/fd/{}", std::os::unix::process::parent_id(), place.as_raw_fd());
        let is_there = fs::read_link(&path).is_ok_and(|link| link == Path::new("/"));
        i32::from(!is_there || !fs::metadata(&path).is_ok_and(|status| status.is_dir()))
    });
    report.check_eq(of_other.wait(), Exit(0), "...and another program sees what it leads to");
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

fn above(folder: &fs::File) -> Option<fs::File> {
    const DIRECTORY: c_int = 0o200_000;
    // SAFETY: the path ends with a zero.
    let number = result(unsafe { openat(folder.as_raw_fd(), c"..".as_ptr(), DIRECTORY) }).ok()?;
    // SAFETY: the descriptor is new and only used here.
    Some(unsafe { fs::File::from_raw_fd(number) })
}

fn check_refusals(report: &mut Report) {
    const EXISTS: c_int = 0;
    const RUNS: c_int = 1;
    let folder = Path::new("/tmp/lxcwd-refusals");
    fs::create_dir_all(folder).expect("mkdir");
    let error_of = |result: std::io::Result<()>| result.err().and_then(|error| error.raw_os_error());
    // SAFETY: the name ends with a zero.
    let can = |name: &CStr, how| result(unsafe { access(name.as_ptr(), how) }).map(|_| ());
    report.check_eq([can(c"", EXISTS), can(c"", RUNS)], [Err(ENOENT); 2], "an empty name is ENOENT");
    report.check_eq(error_of(fs::File::open("").map(|_| ())), Some(ENOENT), "...also for open");
    fs::write(folder.join("text"), "echo").expect("a file");
    let text = c"/tmp/lxcwd-refusals/text";
    report.check_eq([can(text, EXISTS), can(text, RUNS)], [Ok(()), Err(EACCES)], "a text is there, but does not run");
    let error = error_of(std::process::Command::new(folder.join("text")).status().map(|_| ()));
    report.check_eq(error, Some(EACCES), "...and execve says so, too");
    fs::set_permissions(folder.join("text"), fs::Permissions::from_mode(0o755)).expect("chmod");
    report.check_eq(can(text, RUNS), Ok(()), "with the permission it does");
    let missing = folder.join("missing/new");
    report.check_eq(error_of(symlink("a", &missing)), Some(ENOENT), "a link in a folder that is not there is ENOENT");
    report.check_eq(error_of(fs::hard_link(folder.join("text"), &missing)), Some(ENOENT), "...and so is a second name");
    report.check_eq(error_of(symlink("a", folder.join("text/new"))), Some(ENOTDIR), "a file has nothing in it");
    report.check_eq(error_of(fs::create_dir(folder.join("text/new"))), Some(ENOTDIR), "...and no directory either");
    fs::remove_dir_all(folder).expect("rm -r");
}

fn place(path: &CString, flags: c_int) -> Result<fs::File, i32> {
    const ONLY_THE_PLACE: c_int = 0o10_000_000;
    // SAFETY: the path ends with a zero.
    let number = result(unsafe { openat(HERE, path.as_ptr(), ONLY_THE_PLACE | flags) })?;
    // SAFETY: the descriptor is new and only used here.
    Ok(unsafe { fs::File::from_raw_fd(number) })
}

fn target(link: &fs::File) -> Vec<u8> {
    let mut target = [0u8; 64];
    // SAFETY: the name ends with a zero, and the kernel writes at most 64 bytes.
    let len = unsafe { readlinkat(link.as_raw_fd(), c"".as_ptr(), target.as_mut_ptr().cast(), target.len()) };
    target[..usize::try_from(len).unwrap_or(0)].to_vec()
}

/// Programs that must not be led astray by a link open each part of a path like this.
fn check_places(report: &mut Report) {
    const NO_LINKS: c_int = 0o400_000;
    let folder = Path::new("/tmp/lxcwd-places");
    fs::create_dir_all(folder).expect("mkdir");
    symlink("nowhere", folder.join("link")).expect("symlink");
    fs::write(folder.join("file"), "text").expect("a file");
    for (path, leads_to) in [("/tmp/lxcwd-places/link", &b"nowhere"[..]), ("/proc/self/exe", b"/")] {
        let path = CString::new(path).expect("a path");
        let link = place(&path, NO_LINKS);
        let is_link = link.as_ref().is_ok_and(|link| link.metadata().is_ok_and(|data| data.is_symlink()));
        report.check(is_link, format_args!("{path:?} opens as the link that it is"));
        report.check(link.is_ok_and(|link| target(&link).starts_with(leads_to)), "...and says where it leads");
    }
    let link = CString::new("/tmp/lxcwd-places/link").expect("a path");
    report.check_eq(place(&link, 0).err(), Some(ENOENT), "without O_NOFOLLOW it leads to nothing");
    let file = CString::new("/tmp/lxcwd-places/file").expect("a path");
    let mut file = place(&file, 0).expect("O_PATH");
    report.check_eq(file.metadata().map(|data| data.len()).ok(), Some(4), "the place of a file has a size");
    let error = file.read(&mut [0; 4]).err().and_then(|error| error.raw_os_error());
    report.check_eq(error, Some(EBADF), "...but nothing can be read through it");
    fs::remove_dir_all(folder).expect("rm -r");
}

/// `rm -r` goes back up like this in a tree with more than four levels.
fn check_way_up(report: &mut Report) {
    let top = Path::new("/tmp/lxcwd-up");
    fs::create_dir_all(top.join("a/b/c")).expect("mkdir");
    let mut place = fs::File::open(top.join("a/b/c")).expect("open");
    let is_it = |place: &fs::File, path: &Path| {
        let inode = |data: std::io::Result<fs::Metadata>| data.map(|data| data.ino()).ok();
        inode(place.metadata()) == inode(fs::metadata(path))
    };
    for (gone, path) in [("a/b/c", "a/b"), ("a/b", "a"), ("a", "")] {
        let Some(next) = above(&place) else { break };
        place = next;
        let is_right = is_it(&place, &top.join(path)) && fs::remove_dir(top.join(gone)).is_ok();
        report.check(is_right, format!("from {gone}, .. leads up, and it can go"));
    }
    report.check(is_it(&place, top), "...as far as the top");
    symlink("/usr/bin", top.join("link")).expect("symlink");
    let beside = fs::File::open(top.join("link/..")).expect("open");
    report.check(is_it(&beside, &top.join("link/..")), "behind a link, .. is above its target");
    report.check(!is_it(&beside, top), "...and not above the link");
    fs::write(top.join("file"), "").expect("a file");
    let error = fs::File::open(top.join("file/../link")).err().and_then(|error| error.raw_os_error());
    report.check_eq(error, Some(20), "a file has nothing above it");
    fs::remove_dir_all(top).expect("rm -r");
}

pub fn lxcwd(_: &[String]) -> i32 {
    let mut report = Report::new("LXCWD");
    check_root(&mut report);
    let deep = Path::new("/tmp/lxcwd/projects/-/memory");
    let is_there = fs::create_dir_all(deep).is_ok() && fs::write(deep.join("f"), "ok\n").is_ok();
    report.check(is_there && deep.join("f").is_file(), "a file four new directories deep");
    report.check(fs::remove_dir_all("/tmp/lxcwd").is_ok() && !Path::new("/tmp/lxcwd").exists(), "...goes with them");
    check_links(&mut report);
    check_way_up(&mut report);
    check_places(&mut report);
    check_refusals(&mut report);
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
