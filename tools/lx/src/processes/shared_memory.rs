use std::hint::black_box;
use std::io::{Read, Write, pipe};
use std::os::raw::{c_int, c_void};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

use crate::linux::Ending::Exit;
use crate::linux::{Child, Map, last_error, leave};
use crate::report::Report;
use crate::waits::raw_call;

const SHARE_MEMORY: c_int = 0x100;
const PARENT_WAITS: c_int = 0x4000;
const TELL_BY_SIGNAL: c_int = 17;
const FUTEX: i64 = 202;
const WAIT_IN_MEMORY: usize = 128;
const WAKE_IN_MEMORY: usize = 129;
const STACK: usize = 64 << 10;

unsafe extern "C" {
    fn clone(run: extern "C" fn(*mut c_void) -> c_int, stack: *mut u8, flags: c_int, argument: *mut c_void) -> c_int;
}

struct Shared {
    word: AtomicU32,
    seen: AtomicU32,
    place: AtomicU64,
    stack: Map,
}

impl Shared {
    fn new() -> &'static Self {
        let (word, seen, place) = Default::default();
        Box::leak(Box::new(Self { word, seen, place, stack: Map::anonymous(STACK) }))
    }

    /// `run` may only use this structure and system calls, because the parent's locks and buffers are the child's too.
    fn start(&'static self, run: extern "C" fn(*mut c_void) -> c_int, flags: c_int) -> Child {
        let argument = std::ptr::from_ref(self).cast_mut().cast();
        let top = self.stack.place::<u8>(0).wrapping_add(STACK);
        // SAFETY: the child has a stack of its own, and what it uses stays forever.
        let id = unsafe { clone(run, top, SHARE_MEMORY | TELL_BY_SIGNAL | flags, argument) };
        assert!(id > 0, "clone: error {}", last_error());
        Child(id)
    }
}

fn shared(argument: *mut c_void) -> &'static Shared {
    // SAFETY: `start` passes a structure that is never freed.
    unsafe { &*argument.cast_const().cast() }
}

fn wait_while(word: &AtomicU32, value: u32) {
    while word.load(SeqCst) == value {
        _ = raw_call(FUTEX, [word.as_ptr().addr(), WAIT_IN_MEMORY, value as usize, 0]);
    }
}

fn set(word: &AtomicU32, value: u32) {
    word.store(value, SeqCst);
    _ = raw_call(FUTEX, [word.as_ptr().addr(), WAKE_IN_MEMORY, 1, 0]);
}

extern "C" fn write_slowly(argument: *mut c_void) -> c_int {
    let shared = shared(argument);
    sleep(Duration::from_millis(50));
    let map = Map::anonymous(4096);
    map.set(8, 77_u64);
    shared.place.store(map.forget() as u64, SeqCst);
    shared.word.store(5, SeqCst);
    3
}

fn check_waiting_parent(report: &mut Report) {
    let shared = Shared::new();
    let start = Instant::now();
    let child = shared.start(write_slowly, PARENT_WAITS);
    let (time, word) = (start.elapsed(), shared.word.load(SeqCst));
    report.check_eq(word, 5, "the parent sees what its child wrote");
    report.check(time >= Duration::from_millis(45), format_args!("...once it has ended: {time:.0?}"));
    let place = std::ptr::with_exposed_provenance::<u64>(shared.place.load(SeqCst) as usize + 8);
    // SAFETY: the child mapped this page and left it there.
    report.check_eq(unsafe { place.read_volatile() }, 77, "...and the memory that it mapped");
    report.check_eq(child.wait(), Exit(3), "...and its exit code");
}

extern "C" fn answer(argument: *mut c_void) -> c_int {
    let shared = shared(argument);
    for turn in 0..1000 {
        wait_while(&shared.word, turn);
        set(&shared.seen, shared.word.load(SeqCst));
    }
    4
}

fn check_both_running(report: &mut Report) {
    let shared = Shared::new();
    let child = shared.start(answer, 0);
    let is_right = (1..=1000).all(|turn| {
        set(&shared.word, turn);
        wait_while(&shared.seen, turn - 1);
        shared.seen.load(SeqCst) == turn
    });
    report.check(is_right, "both run and wake each other 1000 times");
    report.check_eq(child.wait(), Exit(4), "...until the child ends");
}

static OUTPUT: AtomicU32 = AtomicU32::new(0);

extern "C" fn outlive(argument: *mut c_void) -> c_int {
    let shared = shared(argument);
    sleep(Duration::from_millis(100));
    let is_there = shared.word.load(SeqCst) == 9;
    let text: &[u8] = if is_there { b"still there" } else { b"gone" };
    _ = raw_call(1, [OUTPUT.load(SeqCst) as usize, text.as_ptr().addr(), text.len(), 0]);
    0
}

fn check_end_of_parent(report: &mut Report) {
    use std::os::fd::AsRawFd;
    let (mut reader, writer) = pipe().expect("a pipe");
    let parent = crate::linux::in_child(|| {
        OUTPUT.store(writer.as_raw_fd() as u32, SeqCst);
        let shared = Shared::new();
        shared.word.store(9, SeqCst);
        shared.start(outlive, 0);
        leave(6)
    });
    drop(writer);
    report.check_eq(parent.wait(), Exit(6), "a parent ends before its child");
    let mut text = String::new();
    reader.read_to_string(&mut text).expect("a text");
    report.check_eq(text.as_str(), "still there", "...which keeps the memory");
}

fn check_programs(report: &mut Report) {
    let error = Command::new("/no/such/program").status().map_err(|error| error.raw_os_error());
    report.check_eq(error.err(), Some(Some(2)), "the parent hears why a program did not start");
    let own = std::env::current_exe().expect("a name");
    let run = || {
        let start = Instant::now();
        let mut child = Command::new(&own).args(["lxshare", "end"]).stdin(Stdio::piped()).spawn().expect("the probe");
        let time = start.elapsed();
        child.stdin.take().expect("a pipe").write_all(b"x").ok();
        assert!(child.wait().is_ok_and(|status| status.success()));
        time
    };
    let median = || {
        let mut times: Vec<_> = (0..15).map(|_| run()).collect();
        times.sort_unstable();
        times[7]
    };
    let small = median();
    let memory = black_box(vec![0x5A_u8; 200 << 20]);
    let stop = std::sync::Arc::new(AtomicU32::new(0));
    let other = spawn({
        let stop = stop.clone();
        move || {
            while stop.load(SeqCst) == 0 {
                let map = Map::anonymous(64 << 10);
                map.fill(3);
                assert!(map.holds(3));
            }
        }
    });
    let large = median();
    stop.store(1, SeqCst);
    report.check(other.join().is_ok(), "programs start while another thread maps memory");
    report.check(memory.iter().all(|&byte| byte == 0x5A), "...and leave the memory of the parent as it was");
    let most = small * 4 + Duration::from_millis(2);
    report.check(large < most, format_args!("a start takes {small:.1?}, and {large:.1?} with 200 MiB more"));
}

pub fn lxshare(arguments: &[String]) -> i32 {
    if arguments.first().is_some_and(|argument| argument == "end") {
        return 0;
    }
    let mut report = Report::new("LXSHARE");
    check_waiting_parent(&mut report);
    check_both_running(&mut report);
    check_end_of_parent(&mut report);
    check_programs(&mut report);
    report.finish()
}
