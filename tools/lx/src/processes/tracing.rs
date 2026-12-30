use std::arch::asm;
use std::ffi::{CString, c_int, c_long};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::thread::sleep;
use std::time::Duration;

use crate::linux::{Child, EINTR, in_child, last_error, result};
use crate::report::Report;
use crate::signals::{Context, Handler, set_action};
use crate::waits::syscall;

const TRACE_ME: c_int = 0;
const PEEK: c_int = 1;
const POKE: c_int = 4;
const GO_ON: c_int = 7;
const STEP: c_int = 9;
const GET_REGISTERS: c_int = 12;
const SET_REGISTERS: c_int = 13;
const ATTACH: c_int = 16;
const DETACH: c_int = 17;
const TO_NEXT_CALL: c_int = 24;
const SET_OPTIONS: c_int = 0x4200;
const GET_MESSAGE: c_int = 0x4201;
const GET_DETAILS: c_int = 0x4202;
const GET_CALL: c_int = 0x420E;

const MARKS_CALLS: usize = 1;
const SHOWS_FORKS: usize = 2;
const SHOWS_CLONES: usize = 8;
const SHOWS_PROGRAMS: usize = 16;

const TRAP: i32 = 5;
const USER: i32 = 10;
const SEGV: i32 = 11;
const ALARM: i32 = 14;
const CONTINUE: i32 = 18;
const STOP: i32 = 19;

const RAX: usize = 10;
const CALL: usize = 15;
const RIP: usize = 16;

const GET_PID: c_long = 39;
const GET_PARENT: c_long = 110;
const SEND_TO_THREAD: c_long = 200;

unsafe extern "C" {
    fn ptrace(request: c_int, id: c_int, address: usize, data: usize) -> c_long;
    fn waitpid(id: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn getpid() -> c_int;
    fn raise(signal: c_int) -> c_int;
    fn pause() -> c_int;
    fn alarm(seconds: u32) -> u32;
    fn execv(path: *const i8, arguments: *const *const i8) -> c_int;
    fn process_vm_readv(
        id: c_int,
        own: *const Stretch,
        n: usize,
        other: *const Stretch,
        m: usize,
        flags: usize,
    ) -> isize;
    fn process_vm_writev(
        id: c_int,
        own: *const Stretch,
        n: usize,
        other: *const Stretch,
        m: usize,
        flags: usize,
    ) -> isize;
}

#[repr(C)]
struct Stretch {
    start: usize,
    len: usize,
}

struct Tracee(c_int);

const fn stopped(signal: i32) -> i32 {
    signal << 8 | 0x7F
}

impl Tracee {
    fn ask(&self, request: c_int, address: usize, data: usize) -> Result<(), i32> {
        // SAFETY: `data` is a number, or leads to room for what the request writes.
        result(unsafe { ptrace(request, self.0, address, data) } as i32).map(|_| ())
    }

    fn go(&self, request: c_int, signal: i32) -> i32 {
        self.ask(request, 0, signal as usize).expect("ptrace");
        self.next()
    }

    fn next(&self) -> i32 {
        const ALSO_THREADS: c_int = 0x4000_0000;
        let mut status = 0;
        // SAFETY: the kernel writes one int.
        let id = unsafe { waitpid(self.0, &mut status, ALSO_THREADS) };
        if id == self.0 { status } else { -last_error() }
    }

    fn registers(&self) -> [u64; 27] {
        let mut registers = [0; 27];
        self.ask(GET_REGISTERS, 0, registers.as_mut_ptr().addr()).expect("PTRACE_GETREGS");
        registers
    }

    fn set(&self, register: usize, value: u64) {
        let mut registers = self.registers();
        registers[register] = value;
        self.ask(SET_REGISTERS, 0, registers.as_ptr().addr()).expect("PTRACE_SETREGS");
    }

    fn message(&self) -> i32 {
        let mut message = 0u64;
        self.ask(GET_MESSAGE, 0, (&raw mut message).addr()).expect("PTRACE_GETEVENTMSG");
        message as i32
    }

    fn details(&self) -> Result<[i32; 32], i32> {
        let mut details = [0; 32];
        self.ask(GET_DETAILS, 0, details.as_mut_ptr().addr()).map(|()| details)
    }

    fn call(&self) -> [u64; 11] {
        let mut facts = [0; 11];
        self.ask(GET_CALL, size_of_val(&facts), facts.as_mut_ptr().addr()).expect("PTRACE_GET_SYSCALL_INFO");
        facts
    }
}

fn call(number: c_long) -> c_long {
    // SAFETY: the calls of this probe only take numbers.
    unsafe { syscall(number) }
}

fn own_id() -> i32 {
    // SAFETY: always sound.
    unsafe { getpid() }
}

fn traced(run: impl FnOnce() -> i32) -> Tracee {
    let child = in_child(|| {
        // SAFETY: only numbers.
        unsafe {
            ptrace(TRACE_ME, 0, 0, 0);
            raise(STOP);
        }
        run()
    });
    let tracee = Tracee(child.id());
    assert_eq!(tracee.next(), stopped(STOP), "the first stop");
    tracee
}

fn check_calls(report: &mut Report) {
    const AT_CALL: u64 = stopped(TRAP | 0x80) as u64;
    let tracee = traced(|| i32::from(call(GET_PARENT) != c_long::from(own_id())));
    tracee.ask(SET_OPTIONS, 0, MARKS_CALLS).expect("PTRACE_SETOPTIONS");
    let before = tracee.go(TO_NEXT_CALL, 0);
    let mut facts = tracee.call();
    let mut status = before;
    while facts[3] != GET_PARENT as u64 {
        assert_eq!([tracee.go(TO_NEXT_CALL, 0), status], [before; 2], "a stop at a call");
        status = tracee.go(TO_NEXT_CALL, 0);
        facts = tracee.call();
    }
    report.check_eq(status as u64, AT_CALL, "PTRACE_SYSCALL stops at a call, with the mark that was asked for");
    report.check_eq([facts[0] as u8, tracee.registers()[CALL] as u8], [1, GET_PARENT as u8], "...which has its number");
    tracee.set(CALL, GET_PID as u64);
    tracee.go(TO_NEXT_CALL, 0);
    let facts = tracee.call();
    report.check_eq([facts[0] as u8, 0], [2, 0], "the next stop is after the call");
    report.check_eq(
        [facts[3], tracee.registers()[RAX]],
        [tracee.0 as u64; 2],
        "...and shows the result of the one put there",
    );
    report.check_eq(tracee.go(GO_ON, 0), 0, "the program sees that result, too");
}

static WORD: AtomicU64 = AtomicU64::new(5);

#[inline(never)]
extern "C" fn place_to_stop(value: i32) -> i32 {
    std::hint::black_box(value) + 1
}

static STACK_SEGMENT: AtomicU64 = AtomicU64::new(0);

/// The CPU puts the exception off until the instruction after this one, which is already the first of the kernel then.
fn touch_watched_segment_on_the_way_into_the_kernel(by_call: bool) -> i32 {
    let place = STACK_SEGMENT.as_ptr();
    // SAFETY: the segment stays the same, and both ways into the kernel come back.
    unsafe {
        if by_call {
            asm!("mov ss, word ptr [{}]", "syscall", in(reg) place, inout("rax") GET_PID => _, out("rcx") _, out("r11") _);
        } else {
            asm!("mov ss, word ptr [{}]", "int3", in(reg) place);
        }
    }
    0
}

fn check_watched_segment(report: &mut Report) {
    const POKE_USER: c_int = 6;
    const DEBUG_REGISTERS: usize = 848;
    const READS_AND_WRITES_OF_TWO_BYTES: usize = 0b0111 << 16;
    let segment: u64;
    // SAFETY: only reads a register.
    unsafe { asm!("mov {:x}, ss", out(reg) segment, options(nomem, nostack)) };
    STACK_SEGMENT.store(segment & 0xFFFF, SeqCst);
    for by_call in [false, true] {
        let tracee = traced(|| touch_watched_segment_on_the_way_into_the_kernel(by_call));
        let set = |register: usize, value| tracee.ask(POKE_USER, DEBUG_REGISTERS + 8 * register, value);
        set(0, STACK_SEGMENT.as_ptr().addr())
            .and_then(|()| set(7, 1 | READS_AND_WRITES_OF_TWO_BYTES))
            .expect("a watchpoint");
        let mut stops = 0;
        let end = loop {
            match tracee.go(GO_ON, 0) {
                status if status == stopped(TRAP) && stops < 10 => stops += 1,
                status => break status,
            }
        };
        let way = if by_call { "syscall" } else { "int3" };
        report.check_eq(
            end,
            0,
            format_args!("a watchpoint that is hit on the way into the kernel by {way} hurts nobody"),
        );
    }
}

fn check_memory(report: &mut Report) {
    let tracee = traced(|| place_to_stop(std::hint::black_box(WORD.load(SeqCst)) as i32));
    let word = WORD.as_ptr().addr();
    let mut found = 0u64;
    let own = Stretch { start: (&raw mut found).addr(), len: 8 };
    let other = Stretch { start: word, len: 8 };
    // SAFETY: both stretches have 8 bytes.
    let len = unsafe { process_vm_readv(tracee.0, &own, 1, &other, 1, 0) };
    report.check_eq((len, found), (8, 5), "process_vm_readv reads a word of the program");
    let new = 20u64;
    let own = Stretch { start: (&raw const new).addr(), len: 8 };
    // SAFETY: as above.
    let len = unsafe { process_vm_writev(tracee.0, &own, 1, &other, 1, 0) };
    report.check_eq(len, 8, "process_vm_writev changes it");
    let place = place_to_stop as extern "C" fn(i32) -> i32 as usize;
    // SAFETY: the C library reads one word.
    let code = unsafe { ptrace(PEEK, tracee.0, place, 0) };
    tracee.ask(POKE, place, (code & !0xFF | 0xCC) as usize).expect("PTRACE_POKETEXT");
    report.check_eq(tracee.go(GO_ON, 0), stopped(TRAP), "a breakpoint in its code stops it");
    let at = tracee.registers()[RIP] as usize;
    report.check_eq(at, place + 1, "...behind the instruction");
    tracee.ask(POKE, place, code as usize).expect("PTRACE_POKETEXT");
    tracee.set(RIP, place as u64);
    let steps: Vec<u64> = (0..3)
        .map(|_| {
            assert_eq!(tracee.go(STEP, 0), stopped(TRAP), "a step");
            tracee.registers()[RIP]
        })
        .collect();
    let is_moving = steps[0] > place as u64 && steps[0] < place as u64 + 16 && steps[1] != steps[0];
    report.check(is_moving, "single steps go on from there");
    report.check_eq(tracee.go(GO_ON, 0), 21 << 8, "the program ends with the changed word");
    report.check_eq(place_to_stop(1), 2, "the code of this process stayed as it was");
}

fn check_signals(report: &mut Report) {
    let tracee = traced(|| {
        // SAFETY: only numbers.
        unsafe { raise(USER) };
        // SAFETY: the address belongs to nobody, which is what this is about.
        unsafe { std::ptr::with_exposed_provenance::<u8>(0x1234).read_volatile() }.into()
    });
    report.check_eq(tracee.go(GO_ON, 0), stopped(USER), "a signal stops the program before it acts");
    report.check_eq(tracee.details().map(|details| details[0]), Ok(USER), "PTRACE_GETSIGINFO knows it");
    report.check_eq(tracee.go(GO_ON, 0), stopped(SEGV), "without the signal the program goes on, up to a bad access");
    report.check_eq(tracee.details().map(|details| details[4]), Ok(0x1234), "...whose address is known");
    // The first one goes to the handler that Rust has for stacks that are too deep, which then removes itself.
    report.check_eq(
        tracee.go(GO_ON, SEGV),
        stopped(SEGV),
        "with the signal its handler runs, and the access fails again",
    );
    const LEFT_A_CORE: i32 = 0x80;
    report.check_eq(tracee.go(GO_ON, SEGV) & !LEFT_A_CORE, SEGV, "without a handler it ends");
}

extern "C" fn do_nothing(_: c_int, _: *mut u8, _: *mut Context) {}

/// `strace` stops at every call, also at the one in which a handler runs and at the one that ends the handler.
fn check_handler(report: &mut Report) {
    const MOST_STOPS: usize = 10_000;
    let tracee = traced(|| {
        set_action(ALARM, do_nothing as Handler as usize, 0, 0).expect("sigaction");
        // SAFETY: the handler above does nothing.
        unsafe { alarm(1) };
        // SAFETY: always sound.
        let is_interrupted = unsafe { pause() } == -1 && last_error() == EINTR;
        if is_interrupted { 0 } else { 1 }
    });
    let mut status = tracee.go(TO_NEXT_CALL, 0);
    let mut alarms = 0;
    for _ in 0..MOST_STOPS {
        status = match status {
            _ if status == stopped(TRAP) => tracee.go(TO_NEXT_CALL, 0),
            _ if status == stopped(ALARM) => {
                alarms += 1;
                tracee.go(TO_NEXT_CALL, ALARM)
            }
            _ => break,
        };
    }
    report.check_eq((status, alarms), (0, 1), "a handler ends a call of a program that stops at each call");
}

fn check_children(report: &mut Report) {
    const FORK: i32 = 1;
    const CLONE: i32 = 3;
    const PROGRAM: i32 = 4;
    const ENDING_WITHOUT_ARGUMENTS: i32 = 2;
    let tracee = traced(|| {
        let ending = in_child(|| 3).wait();
        let sum = std::thread::spawn(|| 4).join().expect("a thread");
        if ending != crate::linux::Ending::Exit(3) || sum != 4 {
            return 1;
        }
        let path = std::env::current_exe().expect("/proc/self/exe").into_os_string().into_encoded_bytes();
        let path = CString::new(path).expect("a path");
        // SAFETY: the list ends with a null pointer.
        unsafe { execv(path.as_ptr(), [path.as_ptr(), std::ptr::null()].as_ptr()) };
        1
    });
    tracee.ask(SET_OPTIONS, 0, SHOWS_FORKS | SHOWS_CLONES | SHOWS_PROGRAMS).expect("PTRACE_SETOPTIONS");
    report.check_eq(tracee.go(GO_ON, 0), stopped(TRAP | FORK << 8), "a fork is an event");
    let child = Tracee(tracee.message());
    report.check_eq(child.next(), stopped(STOP), "...and the child is traced from the start");
    tracee.ask(GO_ON, 0, 0).expect("PTRACE_CONT");
    report.check_eq(child.go(GO_ON, 0), 3 << 8, "the child ends");
    let mut status = tracee.next();
    if status == stopped(17) {
        status = tracee.go(GO_ON, 17);
    }
    report.check_eq(status, stopped(TRAP | CLONE << 8), "a new thread is an event");
    let thread = Tracee(tracee.message());
    report.check_eq(thread.next(), stopped(STOP), "...and it is traced from the start");
    tracee.ask(GO_ON, 0, 0).expect("PTRACE_CONT");
    report.check_eq(thread.go(GO_ON, 0), 0, "its end is reported");
    report.check_eq(tracee.next(), stopped(TRAP | PROGRAM << 8), "a new program is an event");
    report.check_eq(tracee.message(), tracee.0, "...of the same process");
    report.check_eq(tracee.go(GO_ON, 0), ENDING_WITHOUT_ARGUMENTS << 8, "and it runs to its end");
}

fn check_attached(report: &mut Report) {
    let child = in_child(|| {
        sleep(Duration::from_millis(400));
        6
    });
    sleep(Duration::from_millis(50));
    let tracee = Tracee(child.id());
    report.check_eq(tracee.ask(ATTACH, 0, 0), Ok(()), "a running program can be attached to");
    report.check_eq(tracee.next(), stopped(STOP), "...and stops");
    report.check_eq(tracee.ask(DETACH, 0, 0), Ok(()), "it is let go");
    // SAFETY: only numbers.
    let answer = result(unsafe { syscall(SEND_TO_THREAD, c_long::from(tracee.0), c_long::from(CONTINUE)) } as i32);
    report.check_eq(answer, Ok(0), "tkill finds a thread of another process");
    report.check_eq(Child(tracee.0).wait(), crate::linux::Ending::Exit(6), "...and goes on as if nothing had been");
    report.check_eq(tracee.ask(GO_ON, 0, 0), Err(3), "who traces nobody gets ESRCH");
}

pub fn lxtrace(_: &[String]) -> i32 {
    let mut report = Report::new("LXTRACE");
    check_calls(&mut report);
    check_memory(&mut report);
    check_watched_segment(&mut report);
    check_signals(&mut report);
    check_handler(&mut report);
    check_children(&mut report);
    check_attached(&mut report);
    report.finish()
}
