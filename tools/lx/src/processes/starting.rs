use std::arch::asm;
use std::fs::{File, read_to_string};
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::symlink;
use std::process::Command;
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::report::Report;
use crate::waits::{POLL_IN, raw_call, state_of, syscall, thread_id};

const CHILD_ENDS: u64 = 17;
const SHARES_MEMORY: u64 = 0x100;
const PARENT_WAITS: u64 = 0x4000;
const OPENS_CHILD: u64 = 0x1000;
const TELLS_PARENT: u64 = 0x10_0000;
const TELLS_CHILD: u64 = 0x100_0000;

fn start_on_own_stack(flags: u64, code: i32, place: *mut i32) -> i64 {
    let answer;
    // SAFETY: the child only sleeps for a moment and ends, without a use of the stack.
    unsafe {
        asm!(
            "xor r10d, r10d",
            "xor r8d, r8d",
            "syscall",
            "test rax, rax",
            "jnz 2f",
            "mov edi, {code:e}",
            "mov eax, 231",
            "syscall",
            "2:",
            code = in(reg) code,
            inlateout("rax") 56_i64 => answer,
            in("rdi") flags,
            in("rsi") 0,
            in("rdx") place,
            out("r8") _, out("r10") _, out("rcx") _, out("r11") _,
        );
    }
    answer
}

fn check_clone(report: &mut Report) {
    let mut number = -1;
    let id = start_on_own_stack(SHARES_MEMORY | PARENT_WAITS | OPENS_CHILD | CHILD_ENDS, 7, &raw mut number);
    report.check(id > 0, "clone starts a child on the stack of the parent, which waits");
    report.check(number > 2, "...and opens the child for the parent");
    if number > 2 {
        // SAFETY: nobody else owns the new descriptor.
        let child = unsafe { OwnedFd::from_raw_fd(number) };
        report.check_eq(control(number, F_GETFD, 0), Ok(1), "...until it runs another program");
        report.check_eq(
            state_of(child.as_raw_fd(), POLL_IN, 1000),
            POLL_IN,
            "...which can be read when the child has ended",
        );
    }
    report.check_eq(Child(id as i32).wait(), Exit(7), "...and gives its code");
}

fn check_ids(report: &mut Report) {
    const CLONE: i64 = 56;
    let ids = Map::new(4096, READ | WRITE, SHARED | ANONYMOUS, None).expect("shared memory");
    let mut told = 0;
    let flags = TELLS_PARENT | TELLS_CHILD | CHILD_ENDS;
    // SAFETY: without its own stack the child gets a copy of all memory, as from `fork`.
    let id = unsafe { syscall(CLONE, flags, 0_usize, &raw mut told, ids.place::<i32>(0), 0_usize) } as i32;
    if id == 0 {
        let own: i32 = ids.get(0);
        ids.set(4, own);
        leave(i32::from(own != thread_id()));
    }
    report.check_eq((id > 0, told), (true, id), "a fork through clone tells the parent the number of the child");
    report.check_eq(Child(id).wait(), Exit(0), "...and the child its own");
    report.check_eq((ids.get(4), ids.get(0)), (id, id), "...before it runs");
}

fn check_link(report: &mut Report) {
    const LINK: &str = "/tmp/lxstart-link";
    let own = std::env::current_exe().expect("/proc/self/exe");
    _ = std::fs::remove_file(LINK);
    symlink(&own, LINK).expect(LINK);
    let output = Command::new(LINK).args(["lxstart", "named"]).output().expect(LINK).stdout;
    let output = String::from_utf8_lossy(&output).into_owned();
    let (program, name) = output.trim_end().split_once('\n').unwrap_or_default();
    report.check_eq(program, own.to_string_lossy(), "/proc/self/exe of a program behind a link is the program itself");
    report.check_eq(name, "lxstart-link", "...and its name is that of the link");
    std::fs::remove_file(LINK).expect(LINK);
}

fn check_places(report: &mut Report) {
    const COUNT: i32 = 100;
    const LONGER_THAN_CLEANING_UP: Duration = Duration::from_millis(5);
    let codes = (0..COUNT).map(|code| {
        let (mut reader, writer) = std::io::pipe().expect("a pipe");
        let child = in_child(|| {
            let start = Instant::now();
            while start.elapsed() < LONGER_THAN_CLEANING_UP {}
            code
        });
        drop(writer);
        reader.read_to_end(&mut Vec::new()).expect("the end of the pipe");
        child.wait() == Exit(code)
    });
    report.check_eq(codes.filter(|is_right| *is_right).count(), 100, "each child runs on when the one before is gone");
}

fn name_of(thread: i32) -> String {
    let name = read_to_string(format!("/proc/self/task/{thread}/comm")).expect("comm");
    name.trim_end().into()
}

fn rename(name: &std::ffi::CStr) -> Result<i32, i32> {
    raw_call(PRCTL, [SET_NAME, name.as_ptr().addr(), 0, 0])
}

const PRCTL: i64 = 157;
const SET_NAME: usize = 15;

fn check_names(report: &mut Report) {
    const NAME: usize = 16;
    let child = in_child(|| {
        rename(c"a-long-name-for-a-program").expect("prctl");
        let thread = spawn(|| {
            let first = name_of(thread_id());
            rename(c"worker").expect("prctl");
            let mut own = [0_u8; 16];
            raw_call(PRCTL, [NAME, own.as_mut_ptr().addr(), 0, 0]).expect("prctl");
            (first, name_of(thread_id()), own.starts_with(b"worker\0"))
        });
        let (first, second, is_told) = thread.join().expect("the thread");
        let whole = read_to_string("/proc/self/comm").expect("comm");
        let is_right = [first == "a-long-name-for", second == "worker", is_told, whole == "a-long-name-for\n"];
        is_right.iter().zip([1, 2, 4, 8]).filter(|(is_right, _)| !**is_right).map(|(_, bit)| bit).sum()
    });
    report.check_eq(child.wait(), Exit(0), "a program and its threads have names, which they can change");
    report.check_eq(raw_call(PRCTL, [12345, 0, 0, 0]), Err(EINVAL), "prctl refuses what it does not know");
}

fn check_end_of_parent(report: &mut Report) {
    const SIGNAL_WHEN_PARENT_ENDS: usize = 1;
    const GETPPID: i64 = 110;
    let (reader, writer) = std::io::pipe().expect("a pipe");
    let ends_with_parent = |signal: usize| {
        let writer = writer.try_clone().expect("dup");
        in_child(move || {
            let parent = std::process::id() as i32;
            in_child(move || {
                raw_call(PRCTL, [SIGNAL_WHEN_PARENT_ENDS, signal, 0, 0]).expect("prctl");
                _ = std::io::Write::write_all(&mut &writer, b"r");
                while raw_call(GETPPID, [0; 4]) == Ok(parent) {
                    sleep(Duration::from_millis(1));
                }
                if signal != 0 {
                    sleep(Duration::from_secs(5));
                }
                _ = std::io::Write::write_all(&mut &writer, b"e");
                0
            });
            sleep(Duration::from_millis(50));
            0
        })
        .wait()
    };
    let read = |len: usize| {
        let mut bytes = vec![0; len];
        std::io::Read::read_exact(&mut &reader, &mut bytes).expect("a pipe");
        String::from_utf8(bytes).expect("letters")
    };
    report.check_eq(
        (ends_with_parent(0), read(2)),
        (Exit(0), "re".into()),
        "a child without a parent gets another one",
    );
    let ending = ends_with_parent(9);
    drop(writer);
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut &reader, &mut rest).expect("a pipe");
    report.check_eq((ending, rest), (Exit(0), "r".into()), "...or the signal that it asked for");
}

fn check_limits(report: &mut Report) {
    const GET: i64 = 97;
    const SET: i64 = 160;
    const FILES: usize = 7;
    const TOO_MANY_FILES: i32 = 24;
    let get = || {
        let mut both = [0_u64; 2];
        raw_call(GET, [FILES, both.as_mut_ptr().addr(), 0, 0]).map(|_| both)
    };
    let set = |both: [u64; 2]| raw_call(SET, [FILES, both.as_ptr().addr(), 0, 0]);
    let before = get().expect("getrlimit");
    report.check(before[0] > 20 && before[0] <= before[1], "a program has a limit for its open files");
    report.check_eq(set([20, 10]), Err(EINVAL), "...which cannot be above the highest one");
    let child = in_child(|| {
        set([20, before[1]]).expect("setrlimit");
        let files: Vec<_> = std::iter::from_fn(|| File::open("/").ok()).take(30).collect();
        let error = File::open("/").map_err(|error| error.raw_os_error()).err();
        drop(files);
        let text = read_to_string("/proc/self/limits").expect("limits");
        let line = text.lines().find(|line| line.starts_with("Max open files")).unwrap_or_default();
        let words: Vec<_> = line.split_whitespace().skip(3).take(2).map(str::to_owned).collect();
        i32::from(error != Some(Some(TOO_MANY_FILES)) || words != ["20".to_owned(), before[1].to_string()])
    });
    report.check_eq(child.wait(), Exit(0), "a lower limit is kept, and shown in /proc/self/limits");
    report.check_eq(get(), Ok(before), "...in that program only");
    let child = in_child(|| {
        let mut files: Vec<_> = (0..40).map(|_| File::open("/").expect("open")).collect();
        let last = files[39].as_raw_fd();
        let gap = files.remove(0).as_raw_fd();
        set([last as u64 - 5, before[1]]).expect("setrlimit");
        let found = File::open("/").map(|file| file.as_raw_fd()).ok();
        let copies = [duplicate(0, Some(last), 0), control(0, 0, last as usize), control(0, 0, 0)];
        i32::from(found != Some(gap) || copies != [Err(EBADF), Err(EINVAL), Ok(gap)])
    });
    report.check_eq(child.wait(), Exit(0), "it is for the numbers, so a gap below it can be used");
}

fn check_nice(report: &mut Report) {
    const GET: i64 = 140;
    const SET: i64 = 141;
    const PROCESS: usize = 0;
    const GROUP: usize = 1;
    let nice = |kind: usize, who: i32| raw_call(GET, [kind, who as usize, 0, 0]).map(|answer| 20 - answer);
    let child = in_child(|| {
        let before = nice(PROCESS, 0).expect("getpriority");
        raw_call(SET, [PROCESS, 0, before as usize + 3, 0]).expect("setpriority");
        let own = nice(PROCESS, 0) == Ok(before + 3);
        let of_child = in_child(|| i32::from(nice(PROCESS, 0) != Ok(before + 3))).wait();
        let of_thread = spawn(move || nice(PROCESS, 0)).join().expect("the thread") == Ok(before + 3);
        let stat = read_to_string("/proc/self/stat").expect("stat");
        let shown = stat.rsplit(')').next().and_then(|rest| rest.split_whitespace().nth(16)?.parse().ok());
        i32::from(!own || of_child != Exit(0) || !of_thread || shown != Some(before + 3))
    });
    report.check_eq(child.wait(), Exit(0), "a program can be nicer, and hands that on");
    report.check(nice(GROUP, 0).is_ok(), "a group has a nice value");
    report.check_eq(nice(PROCESS, i32::MAX), Err(ESRCH), "...and nobody has none");
    report.check_eq(nice(7, 0), Err(EINVAL), "there are only three kinds");
}

pub fn lxstart(arguments: &[String]) -> i32 {
    if arguments.first().is_some_and(|word| word == "named") {
        let name = read_to_string("/proc/self/comm").expect("comm");
        print!("{}\n{name}", std::env::current_exe().expect("/proc/self/exe").display());
        return 0;
    }
    let mut report = Report::new("LXSTART");
    check_clone(&mut report);
    check_ids(&mut report);
    check_places(&mut report);
    check_link(&mut report);
    check_names(&mut report);
    check_end_of_parent(&mut report);
    check_limits(&mut report);
    check_nice(&mut report);
    report.finish()
}
