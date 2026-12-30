use std::ffi::{CStr, c_char, c_int};
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::os::unix::fs::symlink;

use crate::linux::{EINVAL, last_error};
use crate::report::Report;

const FILE: &CStr = c"/tmp/lxattributes";
const LINK: &CStr = c"/tmp/lxattributes.link";
const EPERM: i32 = 1;
const EEXIST: i32 = 17;
const ERANGE: i32 = 34;
const ENODATA: i32 = 61;
const ONLY_NEW: c_int = 1;
const ONLY_KNOWN: c_int = 2;

unsafe extern "C" {
    fn setxattr(path: *const c_char, name: *const c_char, value: *const u8, len: usize, how: c_int) -> c_int;
    fn lsetxattr(path: *const c_char, name: *const c_char, value: *const u8, len: usize, how: c_int) -> c_int;
    fn getxattr(path: *const c_char, name: *const c_char, value: *mut u8, room: usize) -> isize;
    fn fgetxattr(file: c_int, name: *const c_char, value: *mut u8, room: usize) -> isize;
    fn listxattr(path: *const c_char, names: *mut u8, room: usize) -> isize;
    fn fremovexattr(file: c_int, name: *const c_char) -> c_int;
}

fn counted(answer: isize) -> Result<usize, i32> {
    usize::try_from(answer).map_err(|_| last_error())
}

fn set(name: &CStr, value: &[u8], how: c_int) -> Result<usize, i32> {
    // SAFETY: the kernel reads as many bytes as the value has.
    counted(unsafe { setxattr(FILE.as_ptr(), name.as_ptr(), value.as_ptr(), value.len(), how) } as isize)
}

fn get(name: &CStr, room: usize) -> Result<Vec<u8>, i32> {
    let mut value = vec![0; room];
    // SAFETY: the kernel writes no more than there is room for.
    let len = counted(unsafe { getxattr(FILE.as_ptr(), name.as_ptr(), value.as_mut_ptr(), room) })?;
    value.truncate(len);
    Ok(value)
}

fn list(room: usize) -> Result<Vec<String>, i32> {
    let mut names = vec![0; room];
    // SAFETY: as above.
    let len = counted(unsafe { listxattr(FILE.as_ptr(), names.as_mut_ptr(), room) })?;
    names.truncate(len);
    let mut names: Vec<_> =
        names.split_inclusive(|&byte| byte == 0).map(|name| name.escape_ascii().to_string()).collect();
    names.retain(|name| name.starts_with("user."));
    names.sort();
    Ok(names)
}

pub fn lxattributes(_: &[String]) -> i32 {
    const FIRST: &CStr = c"user.first";
    const SECOND: &CStr = c"user.second";
    let mut report = Report::new("LXATTRIBUTES");
    let [path, link] = [FILE, LINK].map(|path| path.to_str().expect("a path"));
    _ = fs::remove_file(link);
    let file = File::create(path).expect(path);
    symlink(path, link).expect(link);
    report.check_eq(get(FIRST, 100), Err(ENODATA), "a new file has no attributes");
    report.check_eq(set(FIRST, b"one", 0), Ok(0), "it can have one");
    report.check_eq(get(FIRST, 100), Ok(b"one".to_vec()), "...which can be read");
    report.check_eq(set(FIRST, b"more than one", ONLY_KNOWN), Ok(0), "...and replaced");
    // SAFETY: without room nothing is written.
    let len = counted(unsafe { fgetxattr(file.as_raw_fd(), FIRST.as_ptr(), std::ptr::null_mut(), 0) });
    report.check_eq((len, get(FIRST, 5)), (Ok(13), Err(ERANGE)), "its size is told first, and too little room refused");
    let refused = [set(FIRST, b"x", ONLY_NEW), set(SECOND, b"x", ONLY_KNOWN), set(SECOND, b"x", 9)];
    report.check_eq(refused, [Err(EEXIST), Err(ENODATA), Err(EINVAL)], "a program can say whether it has to be new");
    report.check_eq(set(SECOND, b"", ONLY_NEW), Ok(0), "a value can be empty");
    let names = ["user.first\\x00", "user.second\\x00"].map(String::from).to_vec();
    report.check_eq(list(100), Ok(names), "both are listed");
    report.check_eq(list(3), Err(ERANGE), "...if there is room for them");
    // SAFETY: the kernel reads one byte.
    let on_link = counted(unsafe { lsetxattr(LINK.as_ptr(), FIRST.as_ptr(), b"x".as_ptr(), 1, 0) } as isize);
    report.check_eq(on_link, Err(EPERM), "a symbolic link has none itself");
    // SAFETY: the kernel only reads the name.
    let remove = || counted(unsafe { fremovexattr(file.as_raw_fd(), FIRST.as_ptr()) } as isize);
    report.check_eq([remove(), remove()], [Ok(0), Err(ENODATA)], "one can be removed once");
    report.check_eq(get(SECOND, 100), Ok(Vec::new()), "...and the other stays");
    [path, link].into_iter().for_each(|path| fs::remove_file(path).expect(path));
    report.finish()
}
