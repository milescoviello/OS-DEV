use std::ffi::{c_char, c_int};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};

use super::{FILE, FOLDER};
use crate::linux::*;
use crate::report::Report;
use crate::waits::{compare_files, thread_id};

unsafe extern "C" {
    fn readlinkat(folder: c_int, name: *const c_char, room: *mut c_char, len: usize) -> isize;
    fn pwritev(file: c_int, parts: *const [Part; 2], count: c_int, offset: i64) -> isize;
}

fn check_vectors(report: &mut Report) {
    symlink("target", format!("{FOLDER}/link")).expect("symlink");
    let folder = File::open(FOLDER).expect(FOLDER);
    let mut room = [0_u8; 32];
    // SAFETY: the name ends with a zero, and the kernel writes at most what fits.
    let len = unsafe { readlinkat(folder.as_raw_fd(), c"link".as_ptr(), room.as_mut_ptr().cast(), room.len()) };
    report.check(len == 6 && room.starts_with(b"target"), "readlinkat looks in the directory that it gets");
    let mut file = File::options().read(true).write(true).create(true).truncate(true).open(FILE).expect(FILE);
    file.write_all(b"01234567").expect(FILE);
    let parts = [&b"XY"[..], b"Z"].map(|text| Part { start: text.as_ptr().cast_mut().cast(), len: text.len() });
    // SAFETY: the kernel only reads both parts.
    let written = unsafe { pwritev(file.as_raw_fd(), &parts, 2, 2) };
    let mut text = [0; 8];
    file.read_exact_at(&mut text, 0).expect(FILE);
    let place = std::io::Seek::stream_position(&mut file).ok();
    report.check(written == 3 && &text == b"01XYZ567" && place == Some(8), "pwritev writes at its offset and stays");
}

fn check_flags(report: &mut Report) {
    const ACCESS: i32 = 3;
    const TO_READ: i32 = 0;
    const TO_WRITE: i32 = 1;
    const APPEND: i32 = 0o2000;
    let of = |file: &dyn AsRawFd| control(file.as_raw_fd(), F_GETFL, 0).expect("F_GETFL");
    let append = OpenOptions::new().append(true).open(FILE).expect(FILE);
    let (reader, writer) = std::io::pipe().expect("a pipe");
    let found = [of(&File::open(FILE).expect(FILE)) & ACCESS, of(&append) & (ACCESS | APPEND)];
    report.check_eq(found, [TO_READ, TO_WRITE | APPEND], "F_GETFL of files");
    report.check_eq(
        [of(&reader) & ACCESS, of(&writer) & ACCESS],
        [TO_READ, TO_WRITE],
        "F_GETFL of both ends of a pipe",
    );
}

fn check_long_paths(report: &mut Report) {
    const DEPTH: u8 = 14;
    let deep: PathBuf = (0..DEPTH).fold(Path::new(FOLDER).join("deep"), |path, level| {
        path.join(char::from(b'a' + level).to_string().repeat(210))
    });
    report.check(fs::create_dir_all(&deep).is_ok(), "directories go down to a path of 3,000 bytes");
    let [old, new, link] = ["old", "new", "link"].map(|name| deep.join(name));
    let is_moved = fs::write(&old, "deep").and_then(|()| fs::rename(&old, &new)).is_ok();
    let is_right = !old.exists() && fs::metadata(&new).is_ok_and(|data| data.len() == 4);
    report.check(is_moved && is_right, "a file is made and renamed there");
    let names: Vec<_> = fs::read_dir(&deep).expect("getdents64").flatten().map(|entry| entry.file_name()).collect();
    report.check_eq(names, ["new"], "it is listed");
    std::env::set_current_dir(&deep).expect("chdir");
    let place = std::env::current_dir().ok();
    report.check(place.as_ref() == Some(&deep) && File::open("new").is_ok(), "the directory can be entered");
    report.check(
        symlink(&new, &link).is_ok() && fs::read_link(&link).is_ok_and(|path| path == new),
        "a link leads there",
    );
    std::env::set_current_dir("/").expect("chdir");
    let error = File::open(format!("/{}", "x".repeat(4096))).map_err(|error| error.raw_os_error());
    report.check_eq(error.err(), Some(Some(ENAMETOOLONG)), "a name that is too long is refused");
    let top = Path::new(FOLDER).join("deep");
    report.check(fs::remove_dir_all(&top).is_ok() && !top.exists(), "all of it can be removed");
}

fn check_special_files(report: &mut Report) {
    let read = |path: &str| fs::read(path).unwrap_or_default();
    let arguments: Vec<u8> = std::env::args().flat_map(|argument| [argument.as_bytes(), &[0]].concat()).collect();
    report.check(read("/proc/self/cmdline") == arguments, "cmdline has the arguments and zeros between them");
    let first = std::env::vars_os()
        .next()
        .map(|(name, value)| [name.as_encoded_bytes(), b"=", value.as_encoded_bytes()].concat());
    let is_link = |name: &str| std::fs::symlink_metadata(name).is_ok_and(|status| status.is_symlink());
    let file = File::open("/proc/self/exe").expect("/proc/self/exe");
    let descriptor = format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&file));
    let are_links = ["/proc/self/exe", "/proc/self/cwd", &descriptor].map(is_link);
    report.check_eq(are_links, [true; 3], "exe, cwd and descriptors are links");
    let environment = read("/proc/self/environ");
    report.check(first.is_none_or(|first| environment.starts_with(&first)), "environ starts with the first variable");
    report.check(Path::new(&format!("/proc/self/task/{}", thread_id())).is_dir(), "the thread is in /proc/self/task");
    let id = [0; 2].map(|_: i32| read("/proc/sys/kernel/random/boot_id"));
    report.check(id[0].len() == 37 && id[0][14] == b'4' && id[0] == id[1], "boot_id is a UUID that stays the same");
    let has = |path: &str, word: &str| String::from_utf8_lossy(&read(path)).contains(word);
    report.check(
        has("/proc/net/tcp", "local_address") && has("/proc/net/dev", "|bytes") && has("/proc/net/route", "Gateway"),
        "the network tables have their headlines",
    );
    let copy = duplicate(1, None, 0).expect("dup");
    let other = [0; 2].map(|_: i32| File::open("/proc/self/exe").expect("/proc/self/exe"));
    report.check_eq(compare_files(1, copy), Ok(0), "kcmp: a copy of a descriptor is the same file");
    let answer = compare_files(other[0].as_raw_fd(), other[1].as_raw_fd());
    report.check(answer.is_ok_and(|order| order > 0), "kcmp: two openings of a file are not");
    if let Ok(mut terminal) = OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open("/dev/tty") {
        let error = terminal.read(&mut [0]).map_err(|error| error.raw_os_error());
        report.check_eq(error, Err(Some(EAGAIN)), "a terminal without a key does not make a reader wait");
    }
}

pub fn check(report: &mut Report) {
    check_vectors(report);
    check_flags(report);
    check_long_paths(report);
    check_special_files(report);
}
