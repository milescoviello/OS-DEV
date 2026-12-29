use std::fs::{self, File, OpenOptions, Permissions, copy, remove_file, rename};
use std::io::{Read, Write, stdin};
use std::os::fd::AsFd;
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::process::{Command, Stdio};

use super::PAGE;
use crate::linux::Ending::Exit;
use crate::linux::{Map, PRIVATE, READ, WRITE, in_child};
use crate::report::Report;

const PATH: &str = "/tmp/lxpages.dat";
const COPY: &str = "/tmp/lxpages.copy";
const PROGRAM: &str = "/tmp/lxpages.program";
const PAGES: usize = 40;
const LEN: usize = PAGES * PAGE;
const TEXT_FILE_BUSY: i32 = 26;

static MARK: [u8; 16] = *b"lxpages-mark-one";

fn word(seed: u64, at: usize) -> u64 {
    (seed << 48 | at as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

fn new_file(path: &str, seed: u64) -> File {
    let bytes: Vec<u8> = (0..LEN / 8).flat_map(|at| word(seed, at).to_le_bytes()).collect();
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(path).expect(path);
    file.write_all_at(&bytes, 0).expect(path);
    file
}

fn private(file: &File, protection: i32) -> Map {
    Map::new(LEN, protection, PRIVATE, Some((file.as_fd(), 0))).expect("a private mapping")
}

fn is_whole(map: &Map, seed: u64) -> bool {
    map.first_wrong(|at| word(seed, at)).is_none()
}

fn stored(file: &File, page: usize) -> u64 {
    let mut bytes = [0; 8];
    file.read_exact_at(&mut bytes, (page * PAGE) as u64).expect(PATH);
    u64::from_le_bytes(bytes)
}

fn check_writes(report: &mut Report) {
    let file = new_file(PATH, 1);
    let (own, other) = (private(&file, READ | WRITE), private(&file, READ));
    report.check(is_whole(&own, 1) && is_whole(&other, 1), "two private mappings have the bytes of the file");
    own.set(3 * PAGE, 33_u64);
    let is_apart = other.get::<u64>(3 * PAGE) == word(1, 3 * PAGE / 8) && stored(&file, 3) == word(1, 3 * PAGE / 8);
    report.check(is_apart, "what one of them writes stays its own");
    report.check_eq(other.protect(0, LEN, READ | WRITE), Ok(0), "pages that were only read become writable");
    other.set(5 * PAGE, 55_u64);
    let is_apart = own.get::<u64>(5 * PAGE) == word(1, 5 * PAGE / 8) && stored(&file, 5) == word(1, 5 * PAGE / 8);
    report.check(is_apart, "...and what is written there stays its own too");
    file.write_all_at(&77_u64.to_le_bytes(), 7 * PAGE as u64).expect(PATH);
    file.write_all_at(&88_u64.to_le_bytes(), 3 * PAGE as u64).expect(PATH);
    report.check_eq(own.get::<u64>(7 * PAGE), 77, "a write to the file shows in a mapped page");
    report.check_eq(own.get::<u64>(3 * PAGE), 33, "...but not in one that the program wrote to");
    file.set_len(10 * PAGE as u64 + 8).expect(PATH);
    file.set_len(LEN as u64).expect(PATH);
    let is_empty = (10 * PAGE + 8..LEN).step_by(8).all(|at| own.get::<u64>(at) == 0);
    report.check(is_empty, "what was cut off is zero when the file grows again");
    report.check_eq(own.get::<u64>(10 * PAGE), word(1, 10 * PAGE / 8), "...and the rest is still there");
}

fn check_calls(report: &mut Report) {
    let file = new_file(PATH, 2);
    let map = private(&file, READ);
    let mut copy = File::options().read(true).write(true).create(true).truncate(true).open(COPY).expect(COPY);
    // SAFETY: the mapping has that many bytes, and nobody writes to the file.
    let bytes = unsafe { std::slice::from_raw_parts(map.place::<u8>(0), LEN) };
    report.check_eq(copy.write(bytes).ok(), Some(LEN), "a call reads pages that nobody has touched");
    let target = private(&file, READ | WRITE);
    // SAFETY: as above, and only the call writes to it.
    let bytes = unsafe { std::slice::from_raw_parts_mut(target.place::<u8>(0), LEN) };
    report.check_eq(copy.read_at(bytes, 0).ok(), Some(LEN), "a call writes to pages that nobody has touched");
    report.check(is_whole(&target, 2) && stored(&file, 0) == word(2, 0), "...and both have the right bytes");
    remove_file(COPY).expect(COPY);
}

fn check_read_only_fork(report: &mut Report) {
    let map = Map::anonymous(8 * PAGE);
    map.fill(0xAA);
    map.protect(0, map.len, READ).expect("mprotect");
    let child = in_child(|| {
        map.protect(0, map.len, READ | WRITE).expect("mprotect");
        map.fill(0xBB);
        i32::from(!map.holds(0xBB))
    });
    report.check_eq(child.wait(), Exit(0), "a child makes pages writable that were read-only at the fork");
    report.check(map.holds(0xAA), "...and the parent keeps its own bytes");
}

fn check_new_files(report: &mut Report) {
    let is_right = |seed: u64| {
        _ = remove_file(PATH);
        is_whole(&private(&new_file(PATH, seed), READ), seed)
    };
    let wrong = (100..160).filter(|&seed| !is_right(seed)).count();
    report.check_eq(wrong, 0, "a new file never shows the pages of a deleted one");
    let before = private(&File::open(PATH).expect(PATH), READ);
    let next = format!("{PATH}.next");
    new_file(&next, 200);
    rename(&next, PATH).expect(PATH);
    report.check(is_whole(&private(&File::open(PATH).expect(PATH), READ), 200), "a file that takes a name is mapped");
    report.check(is_whole(&before, 159), "...and the mapping of the one before keeps it");
    let short = new_file(PATH, 3);
    short.set_len(5000).expect(PATH);
    let map = private(&short, READ);
    report.check((5000..2 * PAGE).all(|at| map.get::<u8>(at) == 0), "the last page ends with zeros");
    remove_file(PATH).expect(PATH);
}

fn run(argument: &str) -> Command {
    let mut command = Command::new(PROGRAM);
    command.args(["lxpages", argument]);
    command
}

fn open_to_write() -> Result<File, Option<i32>> {
    OpenOptions::new().write(true).open(PROGRAM).map_err(|error| error.raw_os_error())
}

fn check_programs(report: &mut Report) {
    _ = remove_file(PROGRAM);
    copy(std::env::current_exe().expect("a name"), PROGRAM).expect(PROGRAM);
    fs::set_permissions(PROGRAM, Permissions::from_mode(0o755)).expect(PROGRAM);
    let mut running = run("wait").stdin(Stdio::piped()).spawn().expect(PROGRAM);
    report.check_eq(open_to_write().err(), Some(Some(TEXT_FILE_BUSY)), "nobody writes to a program that runs");
    report.check(File::open(PROGRAM).is_ok(), "...but everyone can read it");
    drop(running.stdin.take());
    report.check_eq(running.wait().expect(PROGRAM).code(), Some(0), "...and it ends");
    let mark = || run("mark").status().expect(PROGRAM).code();
    report.check_eq(mark(), Some(i32::from(b'e')), "it runs again");
    let bytes = fs::read(PROGRAM).expect(PROGRAM);
    let is_mark = |part: &[u8]| part.starts_with(&MARK[..13]) && part.ends_with(b"one");
    let places: Vec<_> = bytes.windows(MARK.len()).enumerate().filter(|(_, part)| is_mark(part)).collect();
    let file = open_to_write().expect(PROGRAM);
    places.iter().for_each(|(at, _)| file.write_all_at(b"two", *at as u64 + 13).expect(PROGRAM));
    drop(file);
    report.check_eq(mark(), Some(i32::from(b'o')), "a program that was changed runs as it is now");
    remove_file(PROGRAM).expect(PROGRAM);
}

pub fn lxpages(arguments: &[String]) -> i32 {
    match arguments.first().map(String::as_str) {
        Some("wait") => return stdin().read_to_end(&mut Vec::new()).map_or(1, |_| 0),
        Some("mark") => return i32::from(std::hint::black_box(&MARK)[15]),
        _ => {}
    }
    let mut report = Report::new("LXPAGES");
    check_writes(&mut report);
    check_calls(&mut report);
    check_read_only_fork(&mut report);
    check_new_files(&mut report);
    check_programs(&mut report);
    report.finish()
}
