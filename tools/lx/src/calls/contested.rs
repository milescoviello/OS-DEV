use std::fs::File;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::scope;
use std::time::{Duration, Instant};

use super::FILE;
use crate::linux::*;
use crate::memory::PAGE;
use crate::report::Report;
use crate::waits::raw_call;

const LEN: usize = 2 * PAGE;

fn take_away(map: &Map, stop: &AtomicBool) {
    while !stop.load(Relaxed) {
        map.cut(0, LEN).expect("munmap");
        Map::at(map.address(), LEN, READ | WRITE, PRIVATE | ANONYMOUS | FIXED, None).expect("mmap").forget();
        map.protect(0, LEN, READ).expect("mprotect");
        map.protect(0, LEN, READ | WRITE).expect("mprotect");
    }
}

/// While one thread unmaps and protects the memory, the calls of another go on or answer EFAULT. The kernel once stopped.
pub fn check(report: &mut Report) {
    let [read_file, poll, pread, pwrite, write_file, open, random]: [i64; 7] = [0, 7, 17, 18, 1, 2, 318];
    let map = Map::anonymous(LEN);
    let file = File::options().read(true).write(true).create(true).truncate(false).open(FILE).expect(FILE);
    file.set_len(LEN as u64).expect("ftruncate");
    let (reader, writer) = std::io::pipe().expect("a pipe");
    for end in [reader.as_raw_fd(), writer.as_raw_fd()] {
        control(end, F_SETFL, O_NONBLOCK as usize).expect("F_SETFL");
    }
    let [file, reader, writer] = [file.as_raw_fd(), reader.as_raw_fd(), writer.as_raw_fd()].map(|file| file as usize);
    let (place, stop) = (map.address(), AtomicBool::new(false));
    let (mut moved, mut refused) = (0, 0);
    scope(|scope| {
        scope.spawn(|| take_away(&map, &stop));
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            if let Ok(opened) = raw_call(open, [place, 0, 0, 0]) {
                close(opened);
            }
            let answers = [
                raw_call(pread, [file, place, LEN, 0]),
                raw_call(pwrite, [file, place, LEN, 0]),
                raw_call(write_file, [writer, place, PAGE, 0]),
                raw_call(read_file, [reader, place, PAGE, 0]),
                raw_call(poll, [place, 8, 0, 0]),
                raw_call(random, [place, 256, 0, 0]),
            ];
            moved += answers.iter().filter(|answer| answer.is_ok_and(|len| len > 0)).count();
            refused += answers.iter().filter(|answer| answer.is_err()).count();
        }
        stop.store(true, Relaxed);
    });
    let what = "calls go on or are refused while another thread takes their memory away";
    report.check(moved > 100 && refused > 0, format_args!("{what} ({moved} and {refused})"));
}
