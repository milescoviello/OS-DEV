use super::{MIB, PAGE};
use crate::faults::{catch, try_read, try_write};
use crate::linux::Ending::Exit;
use crate::linux::{ANONYMOUS, DONT_NEED, EINVAL, FIXED, Map, NO_RESERVE, NOTHING, PRIVATE, READ, WRITE, in_child};
use crate::report::Report;

pub fn lxmmap(_: &[String]) -> i32 {
    const LEN: usize = 64 << 10;
    let mut report = Report::new("LXMMAP");
    let free = Map::anonymous(LEN).address();
    match Map::at(free, LEN, READ | WRITE, PRIVATE | ANONYMOUS | FIXED, None) {
        Ok(map) => {
            report.check_eq(map.address(), free, "MAP_FIXED gives the requested address");
            map.fill(0xA5);
            report.check(map.holds(0xA5), "...and memory that keeps what is written");
        }
        Err(error) => report.fail(format_args!("MAP_FIXED: error {error}")),
    }
    let map = Map::anonymous(2 * MIB);
    map.set(0, 0x11_u8);
    report.check_eq(map.protect(0, PAGE, READ), Ok(0), "one page of a mapping becomes read-only");
    map.set(PAGE, 0x22_u8);
    map.set(map.len - 1, 0x33_u8);
    report.check_eq([map.get::<u8>(PAGE), map.get(map.len - 1)], [0x22, 0x33], "...and the rest stays writable");
    report.finish()
}

pub fn lxnone(_: &[String]) -> i32 {
    const LEN: usize = 64 << 10;
    let mut report = Report::new("LXNONE");
    let pattern = |at: usize| (at * 7 + 3) as u8;
    catch();
    let map = Map::anonymous(LEN);
    map.fill_with(pattern);
    report.check_eq(map.protect(0, LEN, NOTHING), Ok(0), "mprotect(PROT_NONE)");
    report.check(try_read(map.place(1234)).is_err(), "reading a page without access faults");
    report.check(try_write(map.place(4321), 0x5A).is_err(), "writing to it faults");
    report.check_eq(map.protect(0, LEN, READ), Ok(0), "mprotect(PROT_READ)");
    report.check_eq(map.first_wrong(pattern), None, "the bytes are still there after PROT_NONE");
    let map = Map::new(LEN, NOTHING, PRIVATE | ANONYMOUS, None).expect("a mapping without access");
    report.check(try_read(map.place(99)).is_err(), "reading a mapping made without access faults");
    let map = Map::anonymous(3 * PAGE);
    map.fill(0x3C);
    report.check_eq(map.protect(PAGE + 64, PAGE, NOTHING), Err(EINVAL), "an unaligned mprotect is refused");
    report.check_eq(try_write(map.place(PAGE), 1), Ok(()), "...and leaves the page before it alone");
    report.finish()
}

/// The kernel once put 2 MiB mappings on aligned places without looking whether the gap was large enough.
pub fn lxvmagap(_: &[String]) -> i32 {
    const NEW: usize = 2 * MIB;
    let mut report = Report::new("LXVMAGAP");
    let _before = Map::anonymous(64 * MIB);
    let map = Map::anonymous(16 * MIB);
    let stamp = |offset: usize| (map.address() + offset) as u64 ^ 0x5DEA_DBEE_F123_4567;
    (0..map.len).step_by(PAGE).for_each(|offset| map.set(offset, stamp(offset)));
    let hole = 4 * MIB + PAGE..6 * MIB + 3 * PAGE;
    report.check_eq(map.cut(hole.start, hole.len()), Ok(0), "a hole that is not aligned to 2 MiB");
    let new = Map::anonymous(NEW);
    (0..NEW).step_by(PAGE).for_each(|offset| new.set(offset, 0xAA_u8));
    let mut pages = (0..map.len).step_by(PAGE).filter(|offset| !hole.contains(offset));
    let wrong = pages.find(|&offset| map.get::<u64>(offset) != stamp(offset));
    report.check_eq(wrong, None, "a new mapping of 2 MiB does not lie over the one behind the hole");
    if !(map.address()..map.address() + map.len).contains(&new.address()) {
        return report.finish();
    }
    new.forget();
    report.finish()
}

fn cage(report: &mut Report, name: &str, size: usize, align: usize) {
    const STRIDE: usize = 64 * MIB;
    let whole = match Map::new(size + align, READ | WRITE, PRIVATE | ANONYMOUS | NO_RESERVE, None) {
        Ok(map) => map,
        Err(error) => {
            return report.fail(format_args!("{name}: reserving {} MiB: error {error}", (size + align) / MIB));
        }
    };
    let head = whole.address().next_multiple_of(align) - whole.address();
    let tail = align - head;
    if head > 0 {
        report.check_eq(whole.cut(0, head), Ok(0), format_args!("{name}: the part in front goes back"));
    }
    if tail > 0 {
        report.check_eq(whole.cut(head + size, tail), Ok(0), format_args!("{name}: the part behind goes back"));
    }
    let places = (0..size).step_by(STRIDE).chain([size - 1]).enumerate();
    places.clone().for_each(|(number, offset)| whole.set(head + offset, number as u8 + 1));
    let is_whole = places.clone().all(|(number, offset)| whole.get::<u8>(head + offset) == number as u8 + 1);
    report.check(is_whole, format_args!("{name}: the aligned middle keeps what is written"));
    whole.cut(head, size).expect("munmap");
    whole.forget();
}

pub fn lxcage(_: &[String]) -> i32 {
    let mut report = Report::new("LXCAGE");
    cage(&mut report, "4 GiB on 4 GiB", 4096 * MIB, 4096 * MIB);
    cage(&mut report, "64 MiB on 64 MiB", 64 * MIB, 64 * MIB);
    cage(&mut report, "1 GiB on 2 MiB", 1024 * MIB, 2 * MIB);
    let map = Map::new(64 * MIB, READ | WRITE, PRIVATE | ANONYMOUS | NO_RESERVE, None).expect("64 MiB");
    report.check_eq(map.cut(32 * MIB, 32 * MIB), Ok(0), "the second half of a mapping goes back");
    map.set(0, 7_u8);
    map.set(32 * MIB - 1, 9_u8);
    report.check_eq([map.get::<u8>(0), map.get(32 * MIB - 1)], [7, 9], "...and the first stays usable");
    report.finish()
}

pub fn lxzero(_: &[String]) -> i32 {
    const LEN: usize = 64 * MIB;
    let mut report = Report::new("LXZERO");
    let map = Map::anonymous(LEN);
    report.check(map.holds(0), "new memory is zero");
    map.fill(0x90);
    report.check_eq(map.advise(0, LEN, DONT_NEED), Ok(0), "madvise(MADV_DONTNEED)");
    report.check(map.holds(0), "memory is zero again after MADV_DONTNEED");
    map.fill(0xDE);
    let place = map.forget();
    let map = Map::at(place, LEN, READ | WRITE, PRIVATE | ANONYMOUS | FIXED, None).expect("MAP_FIXED");
    report.check(map.holds(0), "a mapping put over another is zero");
    map.fill(0x5A);
    drop(map);
    report.check(Map::anonymous(LEN).holds(0), "a mapping at a used address is zero");
    let map = Map::anonymous(16 * MIB);
    let child = in_child(|| i32::from(!map.holds(0)));
    report.check_eq(child.wait(), Exit(0), "memory nobody touched before a fork is zero in the child");
    report.check(map.holds(0), "...and in the parent");
    report.finish()
}

/// The start was once rounded down, and live data in front of it was lost.
fn unaligned_advice(report: &mut Report) {
    let map = Map::anonymous(3 * PAGE);
    map.fill(0xA5);
    for offset in [64, 128] {
        let what = format!("MADV_DONTNEED {offset} bytes into a page is refused");
        report.check_eq(map.advise(PAGE + offset, PAGE, DONT_NEED), Err(EINVAL), what);
    }
    report.check(map.holds(0xA5), "...and takes no byte with it");
}

fn check_forks(report: &mut Report) {
    const MISSING: i32 = 10;
    const EMPTY: i32 = 18;
    const KEPT: i32 = 19;
    const LEN: usize = 8 * PAGE;
    const SECRET: u8 = 0x5E;
    let map = Map::anonymous(LEN);
    map.fill(SECRET);
    let found = [map.advise(PAGE, PAGE, EMPTY), map.advise(2 * PAGE, PAGE, MISSING)];
    let child = in_child(|| {
        let (first, second) = (map.get::<u8>(0), map.get::<u8>(PAGE));
        let is_there = map.sync_part(2 * PAGE, PAGE, 1).is_ok();
        let in_grandchild = in_child(|| i32::from(map.get::<u8>(PAGE) != 0)).wait();
        i32::from(first != SECRET) + 2 * i32::from(second != 0) + 4 * i32::from(is_there || in_grandchild != Exit(0))
    });
    report.check_eq((found, child.wait()), ([Ok(0); 2], Exit(0)), "memory can be empty or missing for a child");
    report.check(map.holds(SECRET), "...and stays with its parent");
    map.advise(PAGE, PAGE, KEPT).expect("madvise");
    let child = in_child(|| i32::from(map.get::<u8>(PAGE) != SECRET));
    report.check_eq(child.wait(), Exit(0), "...who can change its mind");
}

pub fn lxmadv(_: &[String]) -> i32 {
    const LEN: usize = 64 * PAGE;
    const POISON: u8 = 0xE5;
    let mut report = Report::new("LXMADV");
    let map = Map::anonymous(LEN);
    map.fill(POISON);
    report.check_eq(map.advise(0, LEN, DONT_NEED), Ok(0), "MADV_DONTNEED on memory of one process");
    report.check(map.holds(0), "...makes it zero");
    map.fill(POISON);
    let (mut ready, is_ready) = std::io::pipe().expect("a pipe");
    let (goes_on, go_on) = std::io::pipe().expect("a pipe");
    let child = in_child(|| {
        let mut byte = [0];
        let told = std::io::Write::write_all(&mut &is_ready, b"r");
        let heard = std::io::Read::read_exact(&mut &goes_on, &mut byte);
        i32::from(told.is_err() || heard.is_err() || !map.holds(POISON))
    });
    std::io::Read::read_exact(&mut ready, &mut [0]).expect("the child is alive");
    report.check_eq(map.advise(0, LEN, DONT_NEED), Ok(0), "MADV_DONTNEED on memory shared with a child since the fork");
    report.check(map.holds(0), "...makes it zero here");
    std::io::Write::write_all(&mut &go_on, b"g").expect("the child still reads");
    report.check_eq(child.wait(), Exit(0), "...and the child keeps its bytes");
    map.set(0, 0x4242_u16);
    report.check_eq([map.get::<u16>(0), map.get(PAGE)], [0x4242, 0], "the memory is writable again, page by page");
    unaligned_advice(&mut report);
    check_forks(&mut report);
    report.finish()
}
