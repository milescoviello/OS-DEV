use std::fs::{File, metadata, write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::thread::sleep;
use std::time::Duration;

use super::{FILE, FOLDER};
use crate::linux::Ending::{Exit, Signal};
use crate::linux::*;
use crate::memory::PAGE;
use crate::report::Report;
use crate::waits::raw_call;

fn check_times(report: &mut Report) {
    const UTIME: i64 = 132;
    const UTIMES: i64 = 235;
    write(FILE, "file").expect(FILE);
    let path = std::ffi::CString::new(FILE).expect("a path");
    let set = |call: i64, times: &[i64]| raw_call(call, [path.as_ptr().addr(), times.as_ptr().addr(), 0, 0]);
    report.check_eq(set(UTIME, &[1000, 2000]), Ok(0), "utime");
    report.check_eq(metadata(FILE).expect(FILE).mtime(), 2000, "...changes the time of a file");
    report.check_eq(set(UTIMES, &[1000, 5, 3000, 6]), Ok(0), "utimes");
    report.check_eq(metadata(FILE).expect(FILE).mtime(), 3000, "...too");
    report.check_eq(set(UTIMES, &[1000, 5, 3000, 1_000_000]), Err(EINVAL), "...but not with a whole second behind it");
}

fn check_listing(report: &mut Report) {
    const GETDENTS: i64 = 78;
    const FILE_KIND: u8 = 8;
    let folder = File::open(FOLDER).expect(FOLDER);
    let records = Map::anonymous(PAGE);
    let len = raw_call(GETDENTS, [folder.as_raw_fd() as usize, records.address(), PAGE, 0]).expect("getdents") as usize;
    let (mut names, mut at) = (Vec::new(), 0);
    while at < len {
        let size = usize::from(records.get::<u16>(at + 16));
        let name: Vec<u8> = (at + 18..at + size).map(|at| records.get(at)).take_while(|&byte| byte != 0).collect();
        names.push((String::from_utf8(name).expect("a name"), records.get::<u8>(at + size - 1)));
        at += size;
    }
    report.check(names.contains(&("file".into(), FILE_KIND)), format_args!("getdents lists {names:?}"));
}

fn check_memory(report: &mut Report) {
    const MLOCK: i64 = 149;
    const MUNLOCK: i64 = 150;
    const MINCORE: i64 = 27;
    let map = Map::anonymous(4 * PAGE);
    map.set(PAGE, 1_u8);
    let present = Map::anonymous(PAGE);
    let look = || raw_call(MINCORE, [map.address(), map.len, present.address(), 0]).map(|_| present.get::<[u8; 4]>(0));
    report.check_eq(look(), Ok([0, 1, 0, 0]), "mincore shows which pages are there");
    report.check_eq(raw_call(MLOCK, [map.address(), 2 * PAGE, 0, 0]), Ok(0), "mlock");
    report.check_eq(look(), Ok([1, 1, 0, 0]), "...brings them in");
    report.check_eq(raw_call(MUNLOCK, [map.address(), 2 * PAGE, 0, 0]), Ok(0), "munlock");
    let start = map.address();
    drop(map);
    report.check_eq(raw_call(MINCORE, [start, PAGE, present.address(), 0]), Err(ENOMEM), "...and nothing is no page");
}

fn check_child(report: &mut Report) {
    const OPEN: i64 = 434;
    const SEND: i64 = 424;
    const TERM: i32 = 15;
    let child = in_child(|| {
        sleep(Duration::from_secs(5));
        1
    });
    let number = raw_call(OPEN, [child.id() as usize, 0, 0, 0]).expect("pidfd_open");
    report.check_eq(raw_call(SEND, [number as usize, 0, 0, 0]), Ok(0), "a child is asked through its descriptor");
    report.check_eq(raw_call(SEND, [number as usize, TERM as usize, 0, 0]), Ok(0), "...and gets a signal");
    report.check_eq(child.wait(), Signal(TERM), "...which ends it");
    report.check_eq(raw_call(SEND, [number as usize, 0, 0, 0]), Err(ESRCH), "...so that it is gone");
    close(number);
}

fn shares() -> i32 {
    const SET: i64 = 144;
    const GET: i64 = 145;
    const BATCH: usize = 3;
    const IDLE: usize = 5;
    const FOR_CHILDREN: usize = 0x4000_0000;
    let none = 0_i32;
    let set = |policy: usize| raw_call(SET, [0, policy, (&raw const none).addr(), 0]);
    let get = || raw_call(GET, [0; 4]);
    let inherited = |wanted: usize| in_child(|| i32::from(get() != Ok(wanted as i32))).wait() == Exit(0);
    let found = [
        (set(BATCH), get(), inherited(BATCH)),
        (set(IDLE), get(), inherited(IDLE)),
        (set(IDLE | FOR_CHILDREN), get(), inherited(IDLE)),
    ];
    let wanted = [BATCH, IDLE, IDLE | FOR_CHILDREN].map(|policy| (Ok(0), Ok(policy as i32), true));
    i32::from(found != wanted || set(4) != Err(EINVAL))
}

fn check_policies(report: &mut Report) {
    const HIGHEST: i64 = 146;
    const LOWEST: i64 = 147;
    const ATTRIBUTES: i64 = 315;
    const SET_ATTRIBUTES: i64 = 314;
    const NICE_AT: usize = 16;
    let ask = |policy: usize| [HIGHEST, LOWEST].map(|call| raw_call(call, [policy, 0, 0, 0]));
    report.check_eq((ask(0), ask(1)), ([Ok(0); 2], [Ok(99), Ok(1)]), "each policy has its priorities");
    let attributes = Map::anonymous(PAGE);
    let answer = raw_call(ATTRIBUTES, [0, attributes.address(), PAGE, 0]);
    report.check(answer == Ok(0) && attributes.get::<u32>(0) >= 48, "sched_getattr describes a thread");
    let child = in_child(|| {
        attributes.set(NICE_AT, 7_i32);
        let is_set = raw_call(SET_ATTRIBUTES, [0, attributes.address(), 0, 0]) == Ok(0);
        attributes.set(NICE_AT, 0_i32);
        let is_read = raw_call(ATTRIBUTES, [0, attributes.address(), PAGE, 0]) == Ok(0);
        i32::from(!is_set || !is_read || attributes.get::<i32>(NICE_AT) != 7)
    });
    report.check_eq(child.wait(), Exit(0), "...and sched_setattr changes one");
    report.check_eq(in_child(shares).wait(), Exit(0), "a program can ask for less of a CPU, also for its children");
}

pub fn check(report: &mut Report) {
    check_times(report);
    check_listing(report);
    check_memory(report);
    check_child(report);
    check_policies(report);
}
