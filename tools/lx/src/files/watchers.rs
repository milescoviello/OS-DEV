use std::ffi::CString;
use std::fs::{
    self, File, OpenOptions, create_dir, create_dir_all, hard_link, remove_dir, remove_dir_all, remove_file, rename,
    write,
};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::thread::{sleep, spawn};
use std::time::Duration;

use crate::linux::Ending::Exit;
use crate::linux::{EEXIST, EINVAL, ENOENT, ENOTDIR, F_SETFL, O_NONBLOCK, control, in_child, last_error};
use crate::report::Report;
use crate::waits::{Wanted, poll, raw_call};

const PLACE: &str = "/tmp/lxwatch";
const EVERYTHING: u32 = 0xFFF;
const ONLY_DIRECTORIES: u32 = 1 << 24;
const ONLY_NEW: u32 = 1 << 28;
const ADDS: u32 = 1 << 29;
const ONCE: u32 = 1 << 31;
const NAMES: [(u32, &str); 15] = [
    (0x1, "read"),
    (0x2, "written"),
    (0x4, "facts"),
    (0x8, "closed-written"),
    (0x10, "closed"),
    (0x20, "opened"),
    (0x40, "from"),
    (0x80, "to"),
    (0x100, "made"),
    (0x200, "removed"),
    (0x400, "gone"),
    (0x800, "moved"),
    (0x4000, "lost"),
    (0x8000, "ended"),
    (0x4000_0000, "directory"),
];

struct Watcher(File);

impl Watcher {
    fn new() -> Self {
        const INOTIFY_INIT: i64 = 294;
        let file = raw_call(INOTIFY_INIT, [O_NONBLOCK as usize, 0, 0, 0]).expect("inotify_init1");
        // SAFETY: the call returned a new descriptor, which belongs to nobody else.
        Self(unsafe { File::from_raw_fd(file) })
    }

    fn add(&self, path: &str, mask: u32) -> Result<i32, i32> {
        const ADD: i64 = 254;
        let path = CString::new(path).expect("no zero");
        raw_call(ADD, [self.0.as_raw_fd() as usize, path.as_ptr().addr(), mask as usize, 0])
    }

    fn remove(&self, watch: i32) -> Result<i32, i32> {
        const REMOVE: i64 = 255;
        raw_call(REMOVE, [self.0.as_raw_fd() as usize, watch as usize, 0, 0])
    }

    fn told(&mut self) -> Vec<String> {
        let mut bytes = [0; 8192];
        let (mut all, mut cookies) = (Vec::new(), Vec::new());
        while let Ok(len @ 1..) = self.0.read(&mut bytes) {
            let mut rest = &bytes[..len];
            while let Some((numbers, after)) = rest.split_first_chunk::<16>() {
                let number =
                    |at: usize| u32::from_ne_bytes([numbers[at], numbers[at + 1], numbers[at + 2], numbers[at + 3]]);
                let (name, after) = after.split_at(number(12) as usize);
                let name = name.split(|&byte| byte == 0).next().unwrap_or_default();
                let what: Vec<_> =
                    NAMES.iter().filter(|(bit, _)| number(4) & bit != 0).map(|(_, name)| *name).collect();
                let cookie = match number(8) {
                    0 => String::new(),
                    cookie => {
                        let known = cookies.iter().position(|&known| known == cookie);
                        let place = known.unwrap_or_else(|| {
                            cookies.push(cookie);
                            cookies.len() - 1
                        });
                        format!(" #{place}")
                    }
                };
                let line =
                    format!("{} {} {}{cookie}", number(0).cast_signed(), what.join("+"), String::from_utf8_lossy(name));
                all.push(line.replace("  ", " ").trim_end().to_owned());
                rest = after;
            }
        }
        all
    }
}

fn place(name: &str) -> String {
    format!("{PLACE}/{name}")
}

fn check_a_directory(report: &mut Report) {
    let mut watcher = Watcher::new();
    report.check_eq(watcher.add(PLACE, EVERYTHING), Ok(1), "a directory is watched");
    write(place("new"), "text").expect("a file");
    report.check_eq(
        watcher.told(),
        ["1 made new", "1 opened new", "1 written new", "1 closed-written new"],
        "a new file",
    );
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(place("own")).expect("a file");
    let expected = ["1 made own", "1 opened own", "1 closed-written own"];
    report.check_eq(watcher.told(), expected, "...and one with rights of its own");
    remove_file(place("own")).expect("no file");
    watcher.told();
    let long = "a-component-with-a-really-long-name-like-build-tools-make-them.module.css.map";
    write(place(long), "").expect("a file");
    let expected = ["made", "opened", "closed-written"].map(|what| format!("1 {what} {long}"));
    report.check_eq(watcher.told(), expected, "...with a long name");
    remove_file(place(long)).expect("no file");
    watcher.told();
    fs::read(place("new")).expect("the file");
    report.check_eq(watcher.told(), ["1 opened new", "1 read new", "1 closed new"], "it is read");
    OpenOptions::new().append(true).open(place("new")).and_then(|mut file| file.write_all(b"more")).expect("more");
    report.check_eq(watcher.told(), ["1 opened new", "1 written new", "1 closed-written new"], "...and gets longer");
    fs::set_permissions(place("new"), PermissionsExt::from_mode(0o600)).expect("chmod");
    report.check_eq(watcher.told(), ["1 facts new"], "...and other permissions");
    write(place("new"), "all new").expect("a file");
    let expected = ["1 opened new", "1 written new", "1 closed-written new"];
    report.check_eq(watcher.told(), expected, "...and is written from the start");
    write(place("new.tmp"), "saved").and_then(|()| rename(place("new.tmp"), place("new"))).expect("an editor");
    let expected = [
        "1 made new.tmp",
        "1 opened new.tmp",
        "1 written new.tmp",
        "1 closed-written new.tmp",
        "1 from new.tmp #0",
        "1 to new #0",
    ];
    report.check_eq(watcher.told(), expected, "an editor saves a file");
    create_dir(place("inside")).expect("a directory");
    symlink("new", place("link")).expect("a link");
    hard_link(place("new"), place("second")).expect("a name");
    let expected = ["1 made+directory inside", "1 made link", "1 made second"];
    report.check_eq(watcher.told(), expected, "a directory, a link and a second name");
    write(place("inside/deep"), "").expect("a file");
    report.check_eq(watcher.told(), Vec::<String>::new(), "what happens further down is not told");
    remove_file(place("inside/deep")).and_then(|()| remove_dir(place("inside"))).expect("no directory");
    [place("link"), place("second"), place("new")].iter().for_each(|path| remove_file(path).expect("no file"));
    let expected = ["1 removed+directory inside", "1 removed link", "1 removed second", "1 removed new"];
    report.check_eq(watcher.told(), expected, "all that goes away again");
}

fn check_a_file(report: &mut Report) {
    let mut watcher = Watcher::new();
    write(place("file"), "text").expect("a file");
    report.check_eq(watcher.add(&place("file"), 0x2 | 0x4 | 0x400 | 0x800), Ok(1), "a file is watched");
    write(place("file"), "more").expect("a file");
    rename(place("file"), place("other")).expect("another name");
    report.check_eq(watcher.told(), ["1 written", "1 moved"], "it is told without a name");
    OpenOptions::new().append(true).open(place("other")).and_then(|mut file| file.write_all(b"more")).expect("more");
    report.check_eq(watcher.told(), ["1 written"], "...also under its new name");
    let open = File::open(place("other")).expect("the file");
    remove_file(place("other")).expect("no file");
    report.check_eq(watcher.told(), ["1 facts"], "a file that is still open loses only its name");
    drop(open);
    sleep(Duration::from_millis(50));
    report.check_eq(watcher.told(), ["1 gone", "1 ended"], "...and is gone after that");
}

fn check_requests(report: &mut Report) {
    let mut watcher = Watcher::new();
    write(place("file"), "").expect("a file");
    report.check_eq(watcher.add(&place("nothing"), EVERYTHING), Err(ENOENT), "what is not there");
    report.check_eq(watcher.add(&place("file"), EVERYTHING | ONLY_DIRECTORIES), Err(ENOTDIR), "only a directory");
    report.check_eq(watcher.add(PLACE, 0), Err(EINVAL), "nothing is wanted");
    report.check_eq(watcher.add(PLACE, 0x100), Ok(1), "new files");
    report.check_eq(watcher.add(PLACE, 0x200 | ADDS), Ok(1), "...and removed ones");
    report.check_eq(watcher.add(PLACE, 0x200 | ONLY_NEW), Err(EEXIST), "a second watch");
    write(place("a"), "").and_then(|()| remove_file(place("a"))).expect("a file");
    report.check_eq(watcher.told(), ["1 made a", "1 removed a"], "...both are told");
    report.check_eq((watcher.remove(1), watcher.remove(1)), (Ok(0), Err(EINVAL)), "a watch ends once");
    report.check_eq(watcher.told(), ["1 ended"], "...which is told");
    report.check_eq(watcher.add(PLACE, 0x100 | ONCE), Ok(2), "a watch for one event");
    write(place("a"), "").and_then(|()| write(place("b"), "")).expect("files");
    report.check_eq(watcher.told(), ["2 made a", "2 ended"], "...hears one");
    let none = watcher.0.read(&mut [0; 64]).map_err(|_| last_error());
    report.check_eq(none, Err(11), "without an event a read does not wait");
}

fn check_waiting(report: &mut Report) {
    let mut watcher = Watcher::new();
    watcher.add(PLACE, 0x100).expect("a watch");
    let late = spawn(|| {
        sleep(Duration::from_millis(60));
        write(place("late"), "").expect("a file");
    });
    let mut wanted = [Wanted { file: watcher.0.as_raw_fd(), wanted: 1, found: 0 }];
    let count = poll(&mut wanted, Some(5000)).expect("poll");
    report.check_eq((count, wanted[0].found), (1, 1), "poll waits for an event");
    late.join().expect("the thread");
    report.check_eq(watcher.0.read(&mut [0; 8]).map_err(|_| last_error()), Err(EINVAL), "too little room for it");
    report.check_eq(watcher.told(), ["1 made late"], "...which it keeps");
    control(watcher.0.as_raw_fd(), F_SETFL, 0).expect("F_SETFL");
    let late = spawn(|| {
        sleep(Duration::from_millis(60));
        write(place("later"), "").expect("a file");
    });
    report.check_eq(watcher.0.read(&mut [0; 64]).ok(), Some(32), "a read waits, too");
    late.join().expect("the thread");
}

fn check_other_ways(report: &mut Report) {
    const FILES: usize = 3000;
    create_dir_all(place("real/below")).and_then(|()| symlink("real", place("way"))).expect("a link to a directory");
    let child = in_child(|| {
        let mut watcher = Watcher::new();
        std::env::set_current_dir(place("way")).expect("chdir");
        let watches = [watcher.add(".", 0xF00), watcher.add(&place("way"), 0xF00)];
        write("one", "").and_then(|()| write(place("way/two"), "")).expect("a file");
        write(place("real/below/../three"), "").expect("a file");
        let told = watcher.told();
        println!("{watches:?} {told:?}");
        i32::from((watches, &told[..]) != ([Ok(1); 2], &["1 made one", "1 made two", "1 made three"].map(String::from)))
    });
    report.check_eq(child.wait(), Exit(0), "\".\", a link and dots lead to the same directory");
    let mut watcher = Watcher::new();
    watcher.add(&place("real/below"), 0xC04).expect("a watch");
    fs::set_permissions(place("real/below"), PermissionsExt::from_mode(0o700)).expect("chmod");
    remove_dir(place("real/below")).expect("rmdir");
    report.check_eq(watcher.told(), ["1 facts+directory", "1 gone", "1 ended"], "a directory tells of itself");
    watcher.add(&place("real"), 0x200).expect("a watch");
    let child = in_child(|| {
        let turn = |number: usize| {
            write(place("real/x"), "").and_then(|()| rename(place("real/x"), place(&format!("real/{number}"))))
        };
        let is_done =
            (0..FILES).all(|number| turn(number).is_ok() && remove_file(place(&format!("real/{number}"))).is_ok());
        i32::from(!is_done)
    });
    let ending = child.wait();
    let count = watcher.told().iter().filter(|line| line.starts_with("2 removed ")).count();
    report.check_eq((ending, count), (Exit(0), FILES), "nothing is lost when much happens");
}

fn check_many(report: &mut Report) {
    const COUNT: usize = 3000;
    let mut watcher = Watcher::new();
    let directories: Vec<_> = (0..COUNT).map(|number| place(&format!("many/{}/{number}", number % 50))).collect();
    directories.iter().for_each(|path| create_dir_all(path).expect("a directory"));
    let watched = directories.iter().filter(|path| watcher.add(path, 0x100).is_ok()).count();
    report.check_eq(watched, COUNT, "3000 directories are watched");
    write(format!("{}/file", directories[2345]), "").expect("a file");
    report.check_eq(watcher.told(), ["2346 made file"], "...and the right one tells");
}

pub fn lxwatch(_: &[String]) -> i32 {
    let mut report = Report::new("LXWATCH");
    _ = remove_dir_all(PLACE);
    create_dir_all(PLACE).expect(PLACE);
    check_a_directory(&mut report);
    check_a_file(&mut report);
    check_requests(&mut report);
    check_waiting(&mut report);
    check_other_ways(&mut report);
    check_many(&mut report);
    remove_dir_all(PLACE).expect(PLACE);
    report.finish()
}
