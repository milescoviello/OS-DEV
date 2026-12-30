use std::fs::{File, create_dir_all, read, remove_dir_all, write};
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::process::Command;
use std::sync::Barrier;
use std::thread::{scope, sleep};
use std::time::{Duration, Instant};

use crate::report::Report;

const PLACE: &str = "/tmp/lxcold";
const FILES: usize = 12;
const READERS: usize = 4;
const BLOCK: usize = 4096;
const BLOCKS: usize = 16;

fn name(file: usize) -> String {
    format!("{PLACE}/{file}")
}

fn content(file: usize) -> Vec<u8> {
    (0..BLOCKS * BLOCK).map(|at| (at * 7 + file * 13 + at / 256) as u8).collect()
}

/// A driver that reads ahead has the least use of this order.
fn read_backwards(file: usize) -> Option<Vec<u8>> {
    let opened = File::open(name(file)).ok()?;
    let mut bytes = vec![0; BLOCKS * BLOCK];
    let mut parts = bytes.chunks_mut(BLOCK).enumerate().rev();
    parts.try_for_each(|(block, part)| opened.read_exact_at(part, (block * BLOCK) as u64)).ok()?;
    Some(bytes)
}

fn forget_all_in_memory() -> bool {
    let is_written = Command::new("sync").status().is_ok_and(|status| status.success());
    is_written && write("/proc/sys/vm/drop_caches", "3").is_ok()
}

/// The disk of the guest writes so slowly that a reader who comes after all of it waits for seconds.
pub fn lxbusydisk(_: &[String]) -> i32 {
    const WRITTEN: usize = 64 << 20;
    const PART: usize = 1 << 20;
    const READ: usize = 300;
    const MOST: Duration = Duration::from_secs(1);
    let mut report = Report::new("LXBUSYDISK");
    create_dir_all(PLACE).expect(PLACE);
    (0..READ).for_each(|file| write(name(file), content(file)).expect(PLACE));
    let is_cold = forget_all_in_memory();
    report.say(format_args!("{}", if is_cold { "nothing is in memory" } else { "it may be in memory" }));
    let mut times = scope(|scope| {
        let writer = scope.spawn(|| {
            let mut file = File::create(format!("{PLACE}/large")).expect(PLACE);
            (0..WRITTEN / PART).for_each(|_| file.write_all(&[7; PART]).expect("write"));
            file.sync_all().expect("fsync");
        });
        let mut times = Vec::new();
        for file in (0..READ).take_while(|_| !writer.is_finished()) {
            let start = Instant::now();
            assert!(read(name(file)).expect(PLACE) == content(file), "file {file} has the wrong content");
            write(format!("{PLACE}/small"), "x").expect(PLACE);
            times.push(start.elapsed());
            sleep(Duration::from_millis(20));
        }
        times
    });
    times.sort();
    let (count, longest) = (times.len(), times.last().copied().unwrap_or(MOST));
    report.check(
        longest < MOST,
        format_args!("while 64 MiB are written, {count} others read and write, the longest for {longest:.1?}"),
    );
    remove_dir_all(PLACE).expect(PLACE);
    report.finish()
}

/// Every reader wants the block that another one is just getting from the disk.
pub fn lxcold(_: &[String]) -> i32 {
    const MOST: Duration = Duration::from_secs(10);
    let mut report = Report::new("LXCOLD");
    create_dir_all(PLACE).expect(PLACE);
    (0..FILES).for_each(|file| write(name(file), content(file)).expect(PLACE));
    let is_cold = forget_all_in_memory();
    report.say(format_args!("{}", if is_cold { "nothing is in memory" } else { "it may be in memory" }));
    let (together, start) = (Barrier::new(READERS), Instant::now());
    let wrong: usize = scope(|scope| {
        let look = || {
            together.wait();
            (0..FILES).filter(|&file| read_backwards(file) != Some(content(file))).count()
        };
        let readers: Vec<_> = (0..READERS).map(|_| scope.spawn(look)).collect();
        readers.into_iter().map(|reader| reader.join().expect("a reader")).sum()
    });
    let time = start.elapsed();
    report.check_eq(wrong, 0, format_args!("{READERS} readers find the content of {FILES} files"));
    report.check(time < MOST, format_args!("...and none waits long for another: {time:.1?}"));
    remove_dir_all(PLACE).expect(PLACE);
    report.finish()
}
