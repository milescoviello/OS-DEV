use std::fs::{self, File};
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;

use super::PAGE;
use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::report::Report;

const PATH: &str = "/tmp/lxshfile";
const LEN: usize = 3 * PAGE;

fn open() -> File {
    File::options().read(true).write(true).open(PATH).expect(PATH)
}

fn map() -> Map {
    Map::shared(open().as_fd(), LEN).expect("a shared mapping")
}

fn check_two_programs(report: &mut Report) {
    let own = map();
    let child = in_child(|| {
        let other = map();
        while other.get::<u8>(0) != 1 {
            std::thread::yield_now();
        }
        other.set(PAGE, 2_u8);
        while other.get::<u8>(0) != 3 {
            std::thread::yield_now();
        }
        0
    });
    own.set(0, 1_u8);
    while own.get::<u8>(PAGE) != 2 {
        std::thread::yield_now();
    }
    own.set(0, 3_u8);
    report.check_eq(child.wait(), Exit(0), "two programs see what the other writes into a file that both map");
}

fn check_calls(report: &mut Report) {
    let (map, file) = (map(), open());
    let byte_at = |at: usize| {
        let mut byte = [0];
        open().read_exact_at(&mut byte, at as u64).map(|()| byte[0]).ok()
    };
    map.set(2 * PAGE + 7, 0x55_u8);
    report.check_eq(byte_at(2 * PAGE + 7), Some(0x55), "read gets what is only in the memory yet");
    file.write_all_at(&[0x66; 20], PAGE as u64 - 10).expect("write");
    let seen = [PAGE - 11, PAGE - 10, PAGE + 9, PAGE + 10].map(|at| map.get::<u8>(at));
    report.check_eq(seen, [0, 0x66, 0x66, 0], "write changes the memory");
    let copy = Map::new(LEN, READ | WRITE, PRIVATE, Some((file.as_fd(), 0))).expect("a private mapping");
    report.check_eq(copy.get::<u8>(2 * PAGE + 7), 0x55, "a new private mapping has it too");
    map.set(PAGE + 100, 0x77_u8);
    file.set_len(PAGE as u64 + 50).expect("ftruncate");
    file.set_len(LEN as u64).expect("ftruncate");
    let seen = [PAGE + 9, PAGE + 100, 2 * PAGE + 7].map(|at| (map.get::<u8>(at), byte_at(at)));
    report.check_eq(seen, [(0x66, Some(0x66)), (0, Some(0)), (0, Some(0))], "what was cut off is gone in both");
    map.set(0, 0x11_u8);
    let mut emptied = File::create(PATH).expect(PATH);
    emptied.write_all(&[0x22; LEN]).expect("write");
    report.check_eq(
        [0, LEN - 1].map(|at| map.get::<u8>(at)),
        [0x22; 2],
        "a file that is written anew is so in the memory",
    );
    map.set(5, 0x33_u8);
}

fn check_size(report: &mut Report) {
    let (file, small) = (open(), map().resize(PAGE).expect("mremap"));
    small.set(9, 0x44_u8);
    let _behind = Map::anonymous(PAGE);
    file.set_len(40 * PAGE as u64).expect("ftruncate");
    let large = small.resize(40 * PAGE).expect("mremap");
    large.set(39 * PAGE + 5, 0x55_u8);
    let mut bytes = [0; 2];
    file.read_exact_at(&mut bytes[..1], 9).expect("read");
    file.read_exact_at(&mut bytes[1..], 39 * PAGE as u64 + 5).expect("read");
    report.check_eq(bytes, [0x44, 0x55], "a mapping of a file shrinks and grows with it");
    file.set_len(LEN as u64).expect("ftruncate");
}

pub fn lxshfile(_: &[String]) -> i32 {
    let mut report = Report::new("LXSHFILE");
    fs::write(PATH, [0; LEN]).expect(PATH);
    check_two_programs(&mut report);
    fs::write(PATH, [0; LEN]).expect(PATH);
    check_size(&mut report);
    fs::write(PATH, [0; LEN]).expect(PATH);
    check_calls(&mut report);
    let left = fs::read(PATH).expect(PATH);
    let is_kept = left.len() == LEN && left[5] == 0x33 && left[4] == 0x22 && left[6] == 0x22;
    report.check(is_kept, "the file keeps all of it when nobody maps it any more");
    fs::remove_file(PATH).expect(PATH);
    report.finish()
}
