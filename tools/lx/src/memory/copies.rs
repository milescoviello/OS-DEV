use std::fs;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::thread::{scope, sleep};
use std::time::Duration;

use super::{MIB, PAGE};
use crate::linux::Ending::Exit;
use crate::linux::{EINVAL, ENOMEM, Map, PRIVATE, READ, WRITE, in_child};
use crate::report::Report;

/// A fork shares the pages for reading only. An mprotect must not make a shared page writable.
pub fn lxcowprot(_: &[String]) -> i32 {
    const LEN: usize = 256 << 10;
    let mut report = Report::new("LXCOWPROT");
    for steps in [&[READ, READ | WRITE][..], &[READ | WRITE]] {
        let map = Map::anonymous(LEN);
        map.fill(0xAA);
        let child = in_child(|| {
            let are_allowed = steps.iter().all(|&protection| map.protect(0, LEN, protection).is_ok());
            map.fill(0xBB);
            i32::from(!are_allowed || !map.holds(0xBB))
        });
        report.check_eq(child.wait(), Exit(0), format_args!("a child writes after {} mprotect", steps.len()));
        report.check(map.holds(0xAA), "...and the parent keeps its own bytes");
    }
    let path = "/tmp/lxcowprot.dat";
    let file = fs::File::options().read(true).write(true).create(true).truncate(true).open(path).expect(path);
    file.set_len(LEN as u64).expect("ftruncate");
    let map = Map::shared(file.as_fd(), LEN).expect("a shared mapping");
    map.fill(0x5C);
    report.check_eq(map.protect(0, LEN, READ), Ok(0), "a written shared mapping becomes read-only");
    report.check_eq(map.sync(), Ok(0), "...and msync");
    let refused = [map.sync_part(1, PAGE, 4), map.sync_part(0, PAGE, 5), map.sync_part(0, PAGE, 8)];
    report.check_eq(refused, [Err(EINVAL); 3], "...which refuses a place inside a page and ways that it does not know");
    let hole = Map::anonymous(3 * PAGE);
    hole.cut(PAGE, PAGE).expect("munmap");
    report.check_eq(hole.sync_part(0, 3 * PAGE, 1), Err(ENOMEM), "...and tells that a place is not mapped");
    drop(map);
    let bytes = fs::read(path).expect(path);
    report.check(bytes == [0x5C; LEN], "...still writes every page to the file");
    fs::remove_file(path).expect(path);
    report.finish()
}

fn slow_forks(report: &mut Report, map: &Map, threads: usize) {
    const FORKS: usize = 40;
    let words = map.len / 8 / threads;
    let wanted = |thread: usize, at: usize| ((thread as u64 + 1) << 40) + at as u64 * 2_654_435_761 % (1 << 40);
    let (stop, wrong, passes) = (AtomicBool::new(false), AtomicU64::new(0), AtomicU64::new(0));
    let place = |thread: usize, at: usize| (thread * words + at) * 8;
    let look = |thread: usize| (0..words).filter(|&at| map.get::<u64>(place(thread, at)) != wanted(thread, at)).count();
    scope(|scope| {
        for thread in 0..threads {
            let (stop, wrong, passes) = (&stop, &wrong, &passes);
            scope.spawn(move || {
                while !stop.load(Relaxed) {
                    (0..words).for_each(|at| map.set(place(thread, at), wanted(thread, at)));
                    wrong.fetch_add(look(thread) as u64, Relaxed);
                    passes.fetch_add(1, Relaxed);
                }
            });
        }
        while passes.load(Relaxed) < threads as u64 {
            sleep(Duration::from_millis(10));
        }
        let clean = (0..FORKS).filter(|_| {
            let child = in_child(|| {
                (0..map.len).step_by(PAGE).for_each(|offset| map.set(offset, 0xC0_FFEE_u64));
                0
            });
            sleep(Duration::from_millis(20));
            child.wait() == Exit(0)
        });
        report.check_eq(clean.count(), FORKS, "children forked beside writing threads end well");
        stop.store(true, Relaxed);
    });
    let late: usize = (0..threads).map(look).sum();
    report.check_eq((wrong.into_inner(), late), (0, 0), "no thread loses a word while the pages are copied");
}

pub fn lxcow(_: &[String]) -> i32 {
    const THREADS: usize = 8;
    const ROUNDS: u64 = 6;
    let mut report = Report::new("LXCOW");
    let map = Map::anonymous(THREADS * 2 * MIB);
    slow_forks(&mut report, &map, THREADS);
    map.fill(0x11);
    for round in 0..ROUNDS {
        let wanted = |at: usize| 0x50 << 56 | (round + 1) << 48 | at as u64;
        in_child(|| 0).wait();
        scope(|scope| {
            for thread in 0..THREADS {
                let map = &map;
                scope.spawn(move || (thread..map.len / 8).step_by(THREADS).for_each(|at| map.set(at * 8, wanted(at))));
            }
        });
        let what = format!("round {round}: eight threads copy the same pages and no write is lost");
        report.check_eq(map.first_wrong(wanted), None, what);
    }
    report.finish()
}

pub fn lxpriv(arguments: &[String]) -> i32 {
    const PATH: &str = "/tmp/lxpriv.bin";
    const LEN: usize = 4 * PAGE;
    let in_file = |at: usize| (at * 7 + 11) as u8;
    let mine = |at: usize| (at * 13 + 64) as u8;
    let private = |protection| {
        let file = fs::File::open(PATH).expect(PATH);
        Map::new(LEN, protection, PRIVATE, Some((file.as_fd(), 0))).expect("a private mapping")
    };
    if arguments.first().is_some_and(|argument| argument == "child") {
        return i32::from(private(READ).first_wrong(in_file).is_some());
    }
    let mut report = Report::new("LXPRIV");
    fs::write(PATH, (0..LEN).map(in_file).collect::<Vec<_>>()).expect(PATH);
    let map = private(READ | WRITE);
    report.check_eq(map.first_wrong(in_file), None, "a private mapping shows the file");
    map.fill_with(mine);
    let other = std::process::Command::new("/proc/self/exe").args(["lxpriv", "child"]).status();
    report.check(other.is_ok_and(|status| status.success()), "another process sees the file, not the private writes");
    let mut bytes = vec![0; LEN];
    fs::File::open(PATH).and_then(|file| file.read_exact_at(&mut bytes, 0)).expect(PATH);
    report.check(bytes.iter().enumerate().all(|(at, &byte)| byte == in_file(at)), "the file is unchanged");
    let child = in_child(|| {
        let is_inherited = map.first_wrong(mine).is_none();
        map.fill(2);
        i32::from(!is_inherited)
    });
    report.check_eq(child.wait(), Exit(0), "a child inherits the private writes");
    report.check_eq(map.first_wrong(mine), None, "...and its own stay in the child");
    fs::remove_file(PATH).expect(PATH);
    report.finish()
}
