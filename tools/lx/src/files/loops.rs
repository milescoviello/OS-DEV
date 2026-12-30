use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;

use crate::linux::{EBUSY, EINVAL};
use crate::report::Report;
use crate::waits::raw_call;

const ATTACH: usize = 0x4C00;
const DETACH: usize = 0x4C01;
const SET_INFO: usize = 0x4C04;
const GET_INFO: usize = 0x4C05;
const REPLACE: usize = 0x4C06;
const LOOK_AGAIN: usize = 0x4C07;
const SECTORS: usize = 0x1260;
const ENXIO: i32 = 6;
const WORDS: usize = 29;
const OFFSET: usize = 3;
const LIMIT: usize = 4;
const NUMBER_AND_FLAGS: [usize; 2] = [5, 6];

fn control(file: &File, request: usize, argument: usize) -> Result<i32, i32> {
    const IOCTL: i64 = 16;
    raw_call(IOCTL, [file.as_raw_fd() as usize, request, argument, 0])
}

fn info(disk: &File) -> Result<[u64; WORDS], i32> {
    let mut info = [0; WORDS];
    control(disk, GET_INFO, info.as_mut_ptr().addr()).map(|_| info)
}

fn sectors(disk: &File) -> Result<u64, i32> {
    let mut count = 0_u64;
    control(disk, SECTORS, (&raw mut count).addr()).map(|_| count)
}

fn image(name: &str, byte: u8) -> (String, File) {
    let path = format!("/tmp/lxloop-{name}");
    fs::write(&path, vec![byte; 8192]).expect("a file");
    let file = OpenOptions::new().read(true).write(true).open(&path).expect("a file");
    (path, file)
}

pub fn lxloop(_: &[String]) -> i32 {
    let mut report = Report::new("LXLOOP");
    let Ok(mut disk) = OpenOptions::new().read(true).write(true).open("/dev/loop7") else {
        report.say("needs /dev/loop7");
        return 0;
    };
    let ((path, file), (other_path, other)) = (image("one", b'a'), image("other", b'b'));
    report.check_eq((info(&disk), control(&disk, DETACH, 0)), (Err(ENXIO), Err(ENXIO)), "a free one has nothing");
    let attached = control(&disk, ATTACH, file.as_raw_fd() as usize);
    let again = control(&disk, ATTACH, other.as_raw_fd() as usize);
    report.check_eq((attached, again), (Ok(0), Err(EBUSY)), "it takes one file");
    report.check_eq(sectors(&disk), Ok(16), "...with its size");
    disk.write_all(b"changed").expect("a write");
    disk.sync_all().expect("a flush");
    let mut start = [0; 8];
    file.read_exact_at(&mut start, 0).expect("a read");
    report.check_eq(&start, b"changeda", "what is written there is in the file");
    let mut part = info(&disk).expect("what it has");
    (part[OFFSET], part[LIMIT]) = (4096, 1024);
    report.check_eq(control(&disk, SET_INFO, part.as_ptr().addr()), Ok(0), "it can show a part of the file");
    file.write_all_at(b"part", 4096).expect("a write");
    let mut start = [0; 5];
    disk.read_exact_at(&mut start, 0).expect("a read");
    report.check_eq((&start, sectors(&disk)), (b"parta", Ok(2)), "...from its first to its last sector");
    let found = info(&disk).map(|info| (info[OFFSET], info[LIMIT], NUMBER_AND_FLAGS.map(|at| info[at] as u32)));
    report.check_eq(found, Ok((4096, 1024, [7, 0])), "...and tells which");
    let refused = control(&disk, REPLACE, other.as_raw_fd() as usize);
    report.check_eq(refused, Err(EINVAL), "another file cannot take its place while it can be written");
    report.check_eq((control(&disk, DETACH, 0), sectors(&disk)), (Ok(0), Ok(0)), "it can be free again");

    let only_read = File::open(&path).expect("a file");
    control(&disk, ATTACH, only_read.as_raw_fd() as usize).expect("a free one");
    report.check(disk.write_at(b"x", 0).is_err(), "a file that is only read makes a disk that is only read");
    file.set_len(12_288).expect("a size");
    let sizes = (sectors(&disk), control(&disk, LOOK_AGAIN, 0), sectors(&disk));
    report.check_eq(sizes, (Ok(16), Ok(0), Ok(24)), "it grows with its file when asked to look");
    file.set_len(8192).expect("a size");
    control(&disk, REPLACE, other.as_raw_fd() as usize).expect("a file as long as the first");
    let mut first = [0; 1];
    File::open("/dev/loop7").and_then(|mut disk| disk.read_exact(&mut first)).expect("a read");
    report.check_eq(first, *b"b", "another file of that size takes its place");
    control(&disk, DETACH, 0).expect("an attached one");
    [path, other_path].iter().for_each(|path| fs::remove_file(path).expect(path));
    report.finish()
}
