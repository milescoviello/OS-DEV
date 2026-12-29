use std::hint::black_box;
use std::os::raw::{c_int, c_void};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::thread::scope;

use super::{MIB, PAGE};
use crate::linux::Ending::Exit;
use crate::linux::{Map, READ, WRITE, in_child};
use crate::report::Report;

const LEN: usize = 64 * MIB;
const WORDS: usize = PAGE / 8;
const NOT_NEEDED: i32 = 4;

unsafe extern "C" {
    fn mremap(start: *mut c_void, old: usize, new: usize, flags: c_int, ...) -> *mut c_void;
}

fn word(at: usize) -> u64 {
    (at as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

fn filled(len: usize) -> Map {
    let map = Map::anonymous(len);
    map.fill_with(word);
    map
}

fn is_right(map: &Map, pages: std::ops::Range<usize>) -> bool {
    (pages.start * WORDS..pages.end * WORDS).all(|at| map.get::<u64>(at * 8) == word(at))
}

fn is_empty(map: &Map, pages: std::ops::Range<usize>) -> bool {
    (pages.start * WORDS..pages.end * WORDS).all(|at| map.get::<u64>(at * 8) == 0)
}

fn check_parts(report: &mut Report) {
    const ALL: usize = LEN / PAGE;
    let map = filled(LEN);
    report.check(is_right(&map, 0..ALL), "64 MiB hold what was written");
    report.check_eq(map.advise(1003 * PAGE, 5 * PAGE, NOT_NEEDED), Ok(0), "five pages in the middle are given back");
    let around = is_right(&map, 0..1003) && is_right(&map, 1008..ALL);
    report.check(is_empty(&map, 1003..1008) && around, "...and are empty, and the ones around are as before");
    report.check_eq(map.protect(3000 * PAGE, PAGE, READ), Ok(0), "one page becomes read-only");
    let child = in_child(|| {
        map.set(3000 * PAGE, 1_u64);
        0
    });
    report.check_eq(child.wait(), crate::linux::Ending::Signal(11), "...so writing there ends a program");
    [2999, 3001].into_iter().for_each(|page| map.set(page * PAGE, word(page * WORDS)));
    report.check(is_right(&map, 2990..3010), "...but not beside it");
    report.check_eq(map.cut(5001 * PAGE, 700 * PAGE), Ok(0), "700 pages are unmapped");
    let around = is_right(&map, 1008..5001) && is_right(&map, 5701..ALL);
    report.check(around, "...and the rest is as before");
}

fn check_fork(report: &mut Report) {
    const ALL: usize = LEN / PAGE;
    let map = filled(LEN);
    let child = in_child(|| {
        let is_same = is_right(&map, 0..ALL);
        (0..ALL).step_by(7).for_each(|page| map.set(page * PAGE + 64, 5_u64));
        i32::from(!is_same || (0..ALL).step_by(7).any(|page| map.get::<u64>(page * PAGE + 64) != 5))
    });
    (3..ALL).step_by(11).for_each(|page| map.set(page * PAGE + 128, 6_u64));
    report.check_eq(child.wait(), Exit(0), "a child has the same memory and writes to it");
    let wanted = |at: usize| if at % WORDS == 16 && (at / WORDS) % 11 == 3 { 6 } else { word(at) };
    report.check_eq(map.first_wrong::<u64>(wanted), None, "...and the parent only sees its own writes");
}

fn check_move(report: &mut Report) {
    const MAY_MOVE: c_int = 1;
    let len = 20 * MIB + 3 * PAGE;
    let map = filled(len);
    let _behind = Map::anonymous(PAGE);
    let start = map.forget();
    // SAFETY: the mapping belongs to nobody else, and its old place is not used again.
    let new = unsafe { mremap(start as *mut c_void, len, 70 * MIB, MAY_MOVE) };
    let place = new.cast::<u64>();
    // SAFETY: the new mapping has all these words.
    let read = |at: usize| unsafe { place.add(at).read_volatile() };
    let is_moved = new.addr() != usize::MAX && (0..len / 8).all(|at| read(at) == word(at));
    report.check(is_moved && (len / 8..70 * MIB / 8).step_by(100).all(|at| read(at) == 0), "it grows and moves");
}

fn check_threads(report: &mut Report) {
    const THREADS: usize = 4;
    const PART: usize = 6 * MIB / PAGE + 3;
    let map = filled(THREADS * PART * PAGE);
    let wrong = AtomicU64::new(0);
    scope(|scope| {
        for thread in 0..THREADS {
            let (map, wrong) = (&map, &wrong);
            scope.spawn(move || {
                let first = thread * PART;
                for turn in 0..400 {
                    let page = first + turn * 37 % (PART - 4);
                    let pages = page..page + 1 + turn % 4;
                    let bad = !is_right(map, pages.clone())
                        || map.advise(pages.start * PAGE, pages.len() * PAGE, NOT_NEEDED).is_err()
                        || !is_empty(map, pages.clone());
                    wrong.fetch_add(u64::from(bad), Relaxed);
                    (pages.start * WORDS..pages.end * WORDS).for_each(|at| map.set(at * 8, word(at)));
                }
            });
        }
    });
    report.check_eq(wrong.into_inner(), 0, "four threads give back and fill parts next to each other");
    report.check(is_right(&map, 0..THREADS * PART), "...and at the end all of it is right");
}

fn check_again(report: &mut Report) {
    const ROUNDS: usize = 12;
    const PART: usize = 16 * MIB / PAGE;
    let is_clean = (0..ROUNDS).all(|round| {
        let map = Map::anonymous(16 * MIB);
        let is_clean = is_empty(&map, 0..PART);
        map.fill_with(word);
        let first = round * 100;
        let is_given = map.advise(first * PAGE, (PART - first) * PAGE, NOT_NEEDED).is_ok();
        is_clean && is_given && is_right(&map, 0..first) && is_empty(&map, first..PART)
    });
    report.check(is_clean, "memory at the same addresses is empty each time");
}

fn resident_kib() -> usize {
    let text = std::fs::read_to_string("/proc/self/statm").expect("statm");
    text.split(' ').nth(1).and_then(|pages| pages.parse::<usize>().ok()).expect("a number") * 4
}

fn check_size(report: &mut Report) {
    let before = resident_kib();
    let map = black_box(filled(LEN));
    let with = resident_kib();
    drop(map);
    let after = resident_kib();
    let used = with.saturating_sub(before) >= 60 << 10 && with - before <= 70 << 10;
    report.check(used, format_args!("64 MiB count as memory that is used: {} KiB", with.saturating_sub(before)));
    report.check(after <= before + 4096, format_args!("...until they are given back: {before} and {after} KiB"));
}

pub fn lxlarge(_: &[String]) -> i32 {
    let mut report = Report::new("LXLARGE");
    let small = black_box(vec![1_u8; 16 * MIB]);
    check_parts(&mut report);
    check_fork(&mut report);
    check_move(&mut report);
    check_threads(&mut report);
    check_again(&mut report);
    check_size(&mut report);
    report.check(small.iter().all(|&byte| byte == 1), "other memory is as before");
    let map = Map::anonymous(PAGE);
    report.check_eq(map.protect(0, PAGE, READ | WRITE), Ok(0), "and the program can go on");
    report.finish()
}
