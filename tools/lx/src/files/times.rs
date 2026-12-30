use std::ffi::CString;
use std::fs::{self, File, FileTimes, Metadata};
use std::io::Error;
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::linux::{EINVAL, ENOENT, ENOTDIR};
use crate::report::Report;

const EEXIST: i32 = 17;
const EISDIR: i32 = 21;
const ENOTEMPTY: i32 = 39;
const ELOOP: i32 = 40;
const PLACE: &str = "/tmp/lxtimes";

unsafe extern "C" {
    fn readdir(directory: *mut u8) -> *const Entry;
    fn opendir(path: *const i8) -> *mut u8;
    fn closedir(directory: *mut u8) -> i32;
}

#[repr(C)]
struct Entry {
    inode: u64,
    next: i64,
    len: u16,
    kind: u8,
    name: [i8; 256],
}

fn at(name: &str) -> String {
    format!("{PLACE}/{name}")
}

fn about(name: &str) -> Metadata {
    fs::symlink_metadata(at(name)).expect("lstat")
}

fn modified(name: &str) -> (i64, i64) {
    let file = about(name);
    (file.mtime(), file.mtime_nsec())
}

fn number<T>(result: Result<T, Error>) -> Result<(), i32> {
    result.map(|_| ()).map_err(|error| error.raw_os_error().unwrap_or(0))
}

fn check_times(report: &mut Report) {
    File::create(at("a")).expect("a file");
    let before = SystemTime::now();
    fs::write(at("a"), "text").expect("write");
    let (written, after) = (about("a").modified().expect("st_mtime"), SystemTime::now());
    let is_now = written + Duration::from_millis(10) > before && written <= after;
    report.check(is_now, "the time of a file is that of the clock, or of its last tick");
    sleep(Duration::from_millis(5));
    fs::write(at("b"), "text").expect("write");
    report.check(modified("a") < modified("b"), "a file that is written 5 ms later is newer");

    let (read, changed) = (UNIX_EPOCH + Duration::new(5, 123_456_789), UNIX_EPOCH + Duration::new(6, 987_654_321));
    let file = File::options().write(true).open(at("a")).expect("open");
    file.set_times(FileTimes::new().set_accessed(read).set_modified(changed)).expect("futimens");
    let found = about("a");
    let times = (found.atime(), found.atime_nsec(), found.mtime(), found.mtime_nsec());
    report.check_eq(times, (5, 123_456_789, 6, 987_654_321), "both times of a file are kept to the nanosecond");
    report.check(found.ctime() > 1_000_000_000, "...and its third one tells when they were set");
    let far = [UNIX_EPOCH - Duration::from_secs(7), UNIX_EPOCH + Duration::from_secs(5_000_000_000)];
    let kept = far.map(|time| {
        file.set_times(FileTimes::new().set_modified(time)).expect("futimens");
        about("a").modified().expect("st_mtime") == time
    });
    report.check_eq(kept, [true; 2], "a time can be before 1970 and after 2038");

    file.set_times(FileTimes::new().set_modified(changed)).expect("futimens");
    let is_kept = |name: &str| modified(name) == (6, 987_654_321);
    fs::rename(at("a"), at("c")).expect("rename");
    fs::hard_link(at("c"), at("d")).expect("link");
    let after_names = is_kept("c");
    fs::remove_file(at("d")).expect("unlink");
    fs::set_permissions(at("c"), fs::Permissions::from_mode(0o600)).expect("chmod");
    report.check(after_names && is_kept("c"), "new names and rights leave the time of the content alone");
}

fn check_directories(report: &mut Report) {
    fs::create_dir(at("dir")).expect("mkdir");
    let steps: [(&str, &dyn Fn()); 4] = [
        ("a new file", &|| fs::write(at("dir/x"), "").expect("write")),
        ("a new name", &|| fs::rename(at("dir/x"), at("dir/y")).expect("rename")),
        ("a new directory", &|| fs::create_dir(at("dir/z")).expect("mkdir")),
        ("a removed file", &|| fs::remove_file(at("dir/y")).expect("unlink")),
    ];
    let is_newer = steps.map(|(what, step)| {
        let before = modified("dir");
        sleep(Duration::from_millis(3));
        step();
        (what, modified("dir") > before)
    });
    report.check(is_newer.iter().all(|(_, is_newer)| *is_newer), format_args!("a directory gets newer: {is_newer:?}"));
    // SAFETY: the stream is only used here, and the entry is copied before the next call.
    let listed = unsafe {
        let path = CString::new(at("dir")).expect("a path");
        let directory = opendir(path.as_ptr());
        let mut listed = Vec::new();
        while let Some(entry) = readdir(directory).as_ref() {
            let name = entry.name.iter().take_while(|&&byte| byte != 0).map(|&byte| byte.cast_unsigned());
            listed.push((String::from_utf8(name.collect()).expect("a name"), entry.inode));
        }
        closedir(directory);
        listed.sort();
        listed
    };
    let wanted = [(".", "dir"), ("..", ""), ("z", "dir/z")].map(|(name, path)| (name.to_owned(), about(path).ino()));
    report.check_eq(listed, wanted, "a listing has the numbers of its files, of itself and of the directory above");
}

fn check_reasons(report: &mut Report) {
    fs::write(at("file"), "").expect("write");
    fs::create_dir_all(at("full/deep")).expect("mkdir");
    fs::create_dir(at("empty")).expect("mkdir");
    for (target, name) in [("two", "one"), ("one", "two"), ("file", "to-file"), ("full", "to-full")] {
        symlink(target, at(name)).expect("symlink");
    }
    report.check(
        about("to-full").is_symlink() && about("to-full/").is_dir(),
        "a slash behind a link leads to its target",
    );
    let write = |name: &str| number(File::create(at(name)));
    let stat = |name: &str| number(fs::metadata(at(name)));
    let rename = |from: &str, to: &str| number(fs::rename(at(from), at(to)));
    let found = [
        ("write a directory", write("full"), Err(EISDIR)),
        ("write new/", write("new/"), Err(EISDIR)),
        ("look at file/", stat("file/"), Err(ENOTDIR)),
        ("look at to-file/", stat("to-file/"), Err(ENOTDIR)),
        ("look at file/x", stat("file/x"), Err(ENOTDIR)),
        ("look at new/x", stat("new/x"), Err(ENOENT)),
        ("follow a circle", stat("one"), Err(ELOOP)),
        ("open a circle", number(File::open(at("one"))), Err(ELOOP)),
        ("a directory over a file", rename("empty", "file"), Err(ENOTDIR)),
        ("a file over a directory", rename("file", "empty"), Err(EISDIR)),
        ("a directory into itself", rename("full", "full/deep/x"), Err(EINVAL)),
        ("over a full directory", rename("empty", "full"), Err(ENOTEMPTY)),
        ("over an empty directory", rename("full", "empty"), Ok(())),
        ("make it again", number(fs::create_dir(at("empty"))), Err(EEXIST)),
        ("go to a file", number(std::env::set_current_dir(at("file"))), Err(ENOTDIR)),
    ];
    let wrong: Vec<_> = found.iter().filter(|(_, found, wanted)| found != wanted).collect();
    report.check(wrong.is_empty(), format_args!("the reasons for {} refusals are Linux's: {wrong:?}", found.len()));
    report.check(Path::new(&at("empty/deep")).is_dir(), "a directory that replaced another brought its content");
}

fn check_removed_directory(report: &mut Report) {
    fs::create_dir(at("gone")).expect("mkdir");
    std::env::set_current_dir(at("gone")).expect("chdir");
    fs::remove_dir(at("gone")).expect("rmdir");
    let place = number(std::env::current_dir());
    std::env::set_current_dir("/").expect("chdir");
    report.check_eq(place, Err(ENOENT), "a removed directory has no name any more");
}

fn check_shared_directory(report: &mut Report) {
    fs::create_dir(at("shared")).expect("mkdir");
    fs::set_permissions(at("shared"), fs::Permissions::from_mode(0o2755)).expect("chmod");
    fs::create_dir(at("shared/below")).expect("mkdir");
    fs::write(at("shared/file"), "").expect("write");
    let modes = ["shared/below", "shared/file"].map(|name| about(name).mode() & 0o7000);
    report.check_eq(modes, [0o2000, 0], "a directory hands its group on to all that is below it");
}

fn check_owners(report: &mut Report) {
    const FAR: u32 = 0x8000_1234;
    if chown(at("file"), Some(FAR), Some(FAR + 1)).is_err() {
        return report.say("only the owner of everything can give files away");
    }
    let found = about("file");
    report.check_eq((found.uid(), found.gid()), (FAR, FAR + 1), "owners have numbers of 32 bits");
}

pub fn lxtimes(_: &[String]) -> i32 {
    let mut report = Report::new("LXTIMES");
    _ = fs::remove_dir_all(PLACE);
    fs::create_dir(PLACE).expect("mkdir");
    check_times(&mut report);
    check_directories(&mut report);
    check_reasons(&mut report);
    check_removed_directory(&mut report);
    check_shared_directory(&mut report);
    check_owners(&mut report);
    fs::remove_dir_all(PLACE).expect("rmdir");
    report.finish()
}
