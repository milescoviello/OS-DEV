use std::fs::{create_dir_all, write};
use std::os::fd::AsFd;
use std::os::unix::fs::symlink;

use super::{FILE, FOLDER};
use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::memory::PAGE;
use crate::report::Report;
use crate::waits::raw_call;

const GETTID: i64 = 186;
const FUTEX: i64 = 202;
const SET_LIST: i64 = 273;
const LEN_OF_HEAD: usize = 24;

const WORD: usize = 128;
const WORD_BEING_TAKEN: usize = 192;
const SECOND: usize = 256;

fn hold_locks(map: &Map) {
    let own = raw_call(GETTID, [0; 4]).expect("gettid") as u32;
    let (head, offset) = (map.address(), 32);
    let entries = [WORD, SECOND].map(|word| head + word - offset);
    map.set(0, [entries[0], offset, head + WORD_BEING_TAKEN - offset]);
    map.set(entries[0] - head, entries[1]);
    map.set(entries[1] - head, head);
    map.set(WORD, own | 0x8000_0000);
    map.set(WORD_BEING_TAKEN, own);
    map.set(SECOND, own + 1);
    raw_call(SET_LIST, [head, LEN_OF_HEAD, 0, 0]).expect("set_robust_list");
}

fn check_locks(report: &mut Report) {
    const GET_LIST: i64 = 274;
    const WAIT: usize = 0;
    let file = std::fs::File::options().read(true).write(true).create(true).truncate(true).open(FILE).expect(FILE);
    file.set_len(PAGE as u64).expect("room");
    let map = Map::shared(file.as_fd(), PAGE).expect("a shared mapping");
    let child = in_child(|| {
        hold_locks(&map);
        std::thread::sleep(std::time::Duration::from_millis(100));
        0
    });
    while map.get::<u32>(WORD) == 0 {
        std::thread::yield_now();
    }
    let (held, other) = (map.get::<u32>(WORD), map.get::<u32>(SECOND));
    let limit = [5_i64, 0];
    raw_call(FUTEX, [map.address() + WORD, WAIT, held as usize, limit.as_ptr().addr()]).ok();
    report.check_eq(map.get::<u32>(WORD), 0xC000_0000, "a lock whose owner ends says so, and wakes who waits");
    report.check_eq(child.wait(), Exit(0), "...");
    report.check_eq(map.get::<u32>(WORD_BEING_TAKEN), 0x4000_0000, "...also one that was just being taken");
    report.check_eq(map.get::<u32>(SECOND), other, "...but not one of somebody else");
    let child = in_child(|| {
        hold_locks(&map);
        std::process::abort()
    });
    child.wait();
    report.check_eq(map.get::<u32>(WORD), 0xC000_0000, "...and after a bad end too");
    report.check_eq(
        raw_call(SET_LIST, [map.address(), 8, 0, 0]),
        Err(EINVAL),
        "a list has the size that Linux gives it",
    );
    let answer = [0_usize; 2];
    let [list, len] = [&raw const answer[0], &raw const answer[1]].map(|place| place.addr());
    let result = raw_call(GET_LIST, [0, list, len, 0]);
    // SAFETY: the kernel has written it.
    let len = unsafe { (&raw const answer[1]).read_volatile() };
    report.check_eq((result, len), (Ok(0), LEN_OF_HEAD), "get_robust_list");
}

fn check_ways_to_open(report: &mut Report) {
    const OPEN: i64 = 437;
    const NO_LINKS: u64 = 4;
    const STAYS_BELOW: u64 = 8;
    let inner = format!("{FOLDER}/inner");
    create_dir_all(&inner).expect("a directory");
    write(FILE, "file").expect(FILE);
    symlink("../file", format!("{inner}/up")).expect("a link");
    symlink("up", format!("{inner}/link")).expect("a link");
    write(format!("{inner}/own"), "own").expect("a file");
    let directory = std::fs::File::open(&inner).expect("the directory");
    let open = |name: &str, way: u64| {
        let name = std::ffi::CString::new(name).expect("a name");
        let how = [0_u64, 0, way];
        let number = std::os::fd::AsRawFd::as_raw_fd(&directory) as usize;
        raw_call(OPEN, [number, name.as_ptr().addr(), how.as_ptr().addr(), 24]).map(close)
    };
    report.check(open("own", 0).is_ok() && open("link", 0).is_ok(), "openat2");
    report.check(open("own", NO_LINKS | STAYS_BELOW).is_ok(), "...without links and only below a directory");
    report.check_eq(open("link", NO_LINKS).err(), Some(ELOOP), "...refuses a link");
    let outside = ["../file", "up", FILE].map(|name| open(name, STAYS_BELOW).err());
    report.check_eq(outside, [Some(EXDEV); 3], "...and what is outside");
    report.check_eq(open("own", 1 << 40).err(), Some(EINVAL), "...and what it does not know");
}

pub fn check(report: &mut Report) {
    check_locks(report);
    check_ways_to_open(report);
}
