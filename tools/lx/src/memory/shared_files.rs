use std::fs::{self, File};
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;

use super::PAGE;
use crate::linux::Ending::{self, Exit};
use crate::linux::*;
use crate::report::Report;
use crate::signals::BUS;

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

fn check_behind_the_end(report: &mut Report) {
    let file = open();
    file.set_len(PAGE as u64 + 5).expect("ftruncate");
    let map = map();
    report.check_eq(
        [PAGE, 2 * PAGE - 1].map(|at| map.get::<u8>(at)),
        [0; 2],
        "the last page of a file ends with zeros",
    );
    let ends = [true, false].map(|is_shared| {
        let flags = if is_shared { SHARED } else { PRIVATE };
        let map = Map::new(LEN, READ, flags, Some((file.as_fd(), 0))).expect("mmap");
        in_child(|| i32::from(map.get::<u8>(2 * PAGE))).wait()
    });
    report.check_eq(ends, [Ending::Signal(BUS); 2], "...and behind it there is nothing: SIGBUS");
    file.set_len(LEN as u64).expect("ftruncate");
    report.check_eq(map.get::<u8>(2 * PAGE), 0, "...until the file is longer");
}

fn check_rights(report: &mut Report) {
    let [reads, writes] = [(true, false), (false, true)]
        .map(|(reads, writes)| File::options().read(reads).write(writes).open(PATH).expect(PATH));
    let ask = |file: &File, protection, flags| Map::new(PAGE, protection, flags, Some((file.as_fd(), 0))).map(|_| ());
    let found = [
        ask(&reads, READ | WRITE, SHARED),
        ask(&reads, READ | WRITE, PRIVATE),
        ask(&reads, READ, SHARED),
        ask(&writes, WRITE, SHARED),
        ask(&reads, READ, 0),
    ];
    let wanted = [Err(EACCES), Ok(()), Ok(()), Err(EACCES), Err(EINVAL)];
    report.check_eq(found, wanted, "a mapping can do what its file is open for");
    let maps = std::fs::read_to_string("/proc/self/maps").expect("maps");
    let map = Map::new(PAGE, READ, SHARED, Some((reads.as_fd(), 0))).expect("mmap");
    let after = std::fs::read_to_string("/proc/self/maps").expect("maps");
    let start = format!("{:x}-", map.address());
    let line = after.lines().find(|line| line.starts_with(&start)).unwrap_or_default();
    report.check(line.contains(" r--s ") && !maps.contains(line), format_args!("...and is shown as shared: {line}"));
}

fn check_moves(report: &mut Report) {
    let old = Map::anonymous(4 * PAGE);
    (0..4).for_each(|page| old.set(page * PAGE, page as u8 + 1));
    let place = Map::anonymous(8 * PAGE);
    place.set(6 * PAGE, 9_u8);
    let to = place.address();
    let moved = old.move_to(6 * PAGE, to).expect("mremap");
    let found = [0, 3, 4].map(|page| moved.get::<u8>(page * PAGE));
    let is_right = moved.address() == to && found == [1, 4, 0] && place.get::<u8>(6 * PAGE) == 9;
    report.check(is_right, format_args!("mremap moves to the place that a program names: {found:?}"));
    moved.forget();
    let refused = [(0, 1), (1, PAGE)].map(|(at, offset)| {
        let map = Map::anonymous(2 * PAGE);
        let to = map.address() + if at == 0 { PAGE } else { 64 * PAGE + 1 };
        let answer = map.move_to(2 * PAGE, to).map(|_| offset);
        answer.err()
    });
    report.check_eq(refused, [Some(EINVAL); 2], "...but not over itself, or inside a page");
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
    check_behind_the_end(&mut report);
    check_rights(&mut report);
    check_moves(&mut report);
    fs::write(PATH, [0; LEN]).expect(PATH);
    check_calls(&mut report);
    let left = fs::read(PATH).expect(PATH);
    let is_kept = left.len() == LEN && left[5] == 0x33 && left[4] == 0x22 && left[6] == 0x22;
    report.check(is_kept, "the file keeps all of it when nobody maps it any more");
    fs::remove_file(PATH).expect(PATH);
    report.finish()
}
