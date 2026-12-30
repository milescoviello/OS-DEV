use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, symlink};
use std::path::Path;

use crate::linux::{EEXIST, ELOOP, ENOENT};
use crate::report::Report;

const HERE: &str = "/tmp/lxlinks";
const IN_MEMORY: &str = "/dev/shm/lxlinks";

fn error_of<T>(result: io::Result<T>) -> Option<i32> {
    result.err().and_then(|error| error.raw_os_error())
}

fn link(target: &str, name: &str) -> String {
    let path = format!("{HERE}/{name}");
    symlink(target, &path).expect(&path);
    path
}

fn check_other_volume(report: &mut Report) {
    let there = |name: &str| format!("{IN_MEMORY}/{name}");
    let to_folder = link(IN_MEMORY, "folder");
    let inside = |name: &str| format!("{to_folder}/{name}");
    fs::write(there("file"), "far").expect("a file");
    report.check(fs::read(inside("file")).is_ok_and(|text| text == b"far"), "a file behind a link to another volume");
    let names: Vec<_> = fs::read_dir(&to_folder).expect("a folder").flatten().map(|entry| entry.file_name()).collect();
    report.check_eq(names, vec![OsString::from("file")], "...is in the list of its folder");
    fs::write(inside("new"), "one").expect("a file");
    fs::create_dir(inside("sub")).expect("a folder");
    report.check(fs::read(there("new")).is_ok_and(|text| text == b"one"), "a new file goes to that volume");
    report.check(Path::new(&there("sub")).is_dir(), "...and so does a new folder");
    fs::rename(inside("new"), there("sub/moved")).expect("a new name");
    fs::hard_link(there("sub/moved"), inside("again")).expect("a second name");
    report.check_eq(
        fs::metadata(there("again")).expect("a file").nlink(),
        2,
        "names behind and beside the link are one",
    );
    fs::remove_file(inside("again")).expect("a file");
    report.check(!Path::new(&there("again")).exists(), "what is removed there is gone");
    let same = |path: &str| fs::metadata(path).map(|file| (file.dev(), file.ino())).ok();
    report.check(same(&inside("file")).is_some() && same(&inside("file")) == same(&there("file")), "it is one file");
    let dangling = link(&there("later"), "dangling");
    report.check_eq(error_of(File::open(&dangling)), Some(ENOENT), "a link to nothing");
    let only_new = OpenOptions::new().write(true).create_new(true).open(&dangling);
    report.check_eq(error_of(only_new), Some(EEXIST), "...is there already for who wants a new file");
    fs::write(&dangling, "now").expect("a file");
    report.check(fs::read(there("later")).is_ok_and(|text| text == b"now"), "...and a file is made where it leads");
}

fn check_way_back(report: &mut Report) {
    fs::write(format!("{HERE}/near"), "near").expect("a file");
    let there = |name: &str| format!("{IN_MEMORY}/{name}");
    for (target, name) in [(&format!("{HERE}/near")[..], "whole"), ("../../..//tmp/lxlinks/near", "steps")] {
        symlink(target, there(name)).expect(name);
        report.check(fs::read(there(name)).is_ok_and(|text| text == b"near"), format_args!("back by {target}"));
    }
    link(&there("whole"), "around");
    report.check(fs::read(format!("{HERE}/around")).is_ok_and(|text| text == b"near"), "there and back again");
    let real = fs::canonicalize(format!("{HERE}/around")).expect("a path");
    report.check_eq(real, Path::new(HERE).join("near"), "...and its real name");
}

fn check_what_the_kernel_makes(report: &mut Report) {
    let nothing = link("/dev/null", "nothing");
    fs::write(&nothing, "text").expect("a device");
    let is_device = fs::metadata(&nothing).is_ok_and(|status| status.file_type().is_char_device());
    report.check(is_device && fs::read(&nothing).is_ok_and(|text| text.is_empty()), "a link to a device");
    link("/dev", "devices");
    let mut zeros = [1; 8];
    let mut device = File::open(format!("{HERE}/devices/zero")).expect("a device");
    report.check(device.read_exact(&mut zeros).is_ok() && zeros == [0; 8], "a device behind a link to its folder");
    let mounts = link("../../proc/self/mounts", "mounts");
    report.check(fs::read_to_string(mounts).is_ok_and(|text| text.contains(" / ")), "a link to the list of mounts");
    let (mut reader, writer) = io::pipe().expect("a pipe");
    let number = std::os::fd::AsRawFd::as_raw_fd(&writer);
    let own = link(&format!("/proc/self/fd/{number}"), "own");
    OpenOptions::new().write(true).open(own).expect("a descriptor").write_all(b"through").expect("a pipe");
    let mut text = [0; 7];
    report.check(reader.read_exact(&mut text).is_ok() && &text == b"through", "a link to an open descriptor");
}

fn check_many(report: &mut Report) {
    const LINUX_FOLLOWS: usize = 40;
    const REFUSES_LINKS: i32 = 0o400_000;
    fs::write(format!("{HERE}/chain0"), "end").expect("a file");
    (1..=LINUX_FOLLOWS + 1).for_each(|at| drop(link(&format!("chain{}", at - 1), &format!("chain{at}"))));
    let read = |at: usize| fs::read(format!("{HERE}/chain{at}"));
    report.check(read(LINUX_FOLLOWS).is_ok_and(|text| text == b"end"), "40 links lead on");
    report.check_eq(error_of(read(LINUX_FOLLOWS + 1)), Some(ELOOP), "...and 41 do not");
    link(".", "same");
    let steps = |count| format!("{HERE}/{}chain0", "same/".repeat(count));
    let found = [LINUX_FOLLOWS, LINUX_FOLLOWS + 1].map(|count| error_of(fs::read(steps(count))));
    report.check_eq(found, [None, Some(ELOOP)], "a path can have as many");
    let refused = OpenOptions::new().read(true).custom_flags(REFUSES_LINKS).open(format!("{HERE}/chain1"));
    report.check_eq(error_of(refused), Some(ELOOP), "a program can refuse links");
}

pub fn lxlinks(_: &[String]) -> i32 {
    let report = &mut Report::new("LXLINKS");
    for folder in [HERE, IN_MEMORY] {
        _ = fs::remove_dir_all(folder);
        fs::create_dir(folder).expect(folder);
    }
    check_other_volume(report);
    check_way_back(report);
    check_what_the_kernel_makes(report);
    check_many(report);
    [HERE, IN_MEMORY].into_iter().for_each(|folder| fs::remove_dir_all(folder).expect(folder));
    report.finish()
}
