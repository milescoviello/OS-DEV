use std::arch::asm;
use std::ffi::c_int;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};

use crate::linux::Ending::{Exit, Signal};
use crate::linux::*;
use crate::report::Report;
use crate::signals::{Context, WITH_CONTEXT, set_action};
use crate::waits::raw_call;

const SECCOMP: i64 = 317;
const PRCTL: i64 = 157;
const GETPPID: i64 = 110;
const GETUID: i64 = 102;
const SET_FILTER: usize = 1;
const ALL_THREADS: usize = 1;
const NO_NEW_PRIVILEGES: usize = 38;
const PASS_CALLS_BACK: usize = 59;

const ALLOW: u32 = 0x7FFF_0000;
const REFUSE: u32 = 0x0005_0000;
const TRAP: u32 = 0x0003_0000;
const END_PROCESS: u32 = 0x8000_0000;

const BAD_ACCESS: c_int = 11;
const BAD_CALL: c_int = 31;

#[repr(C)]
#[derive(Clone, Copy)]
struct Instruction {
    code: u16,
    if_true: u8,
    if_false: u8,
    value: u32,
}

#[repr(C)]
struct Program {
    len: u16,
    start: *const Instruction,
}

#[repr(C)]
struct Info {
    signal: c_int,
    error: c_int,
    code: c_int,
    address: u64,
    call: c_int,
    machine: u32,
}

static CALL: AtomicU32 = AtomicU32::new(0);
static ERROR: AtomicU32 = AtomicU32::new(0);
static CODE: AtomicU32 = AtomicU32::new(0);
static CHOICE: AtomicU32 = AtomicU32::new(0);
static ADDRESS: AtomicU64 = AtomicU64::new(0);

extern "C" fn note(signal: c_int, info: *mut u8, context: *mut Context) {
    const RAX: usize = 13;
    const RIP: usize = 16;
    const REFUSED_LEN: i64 = 2;
    CHOICE.store(0, SeqCst);
    // SAFETY: the kernel passes both, and the program waits until this returns.
    unsafe {
        let (info, registers) = (info.cast::<Info>(), &mut (*context).registers);
        if signal == BAD_ACCESS {
            registers[RIP] += REFUSED_LEN;
        } else {
            CALL.store((*info).call as u32, SeqCst);
            ERROR.store((*info).error as u32, SeqCst);
            CODE.store((*info).code as u32, SeqCst);
            ADDRESS.store((*info).address ^ registers[RIP] as u64, SeqCst);
        }
        registers[RAX] = 77;
    }
}

fn catch(signal: c_int) {
    set_action(signal, note as *const () as usize, WITH_CONTEXT, 0).expect("sigaction");
}

fn filter(flags: usize, wanted: i64, answer: u32) -> Result<i32, i32> {
    let instruction = |code, if_false, value| Instruction { code, if_true: 0, if_false, value };
    let instructions = [
        instruction(0x20, 0, 0),
        instruction(0x15, 1, wanted as u32),
        instruction(0x06, 0, answer),
        instruction(0x06, 0, ALLOW),
    ];
    let program = Program { len: instructions.len() as u16, start: instructions.as_ptr() };
    raw_call(SECCOMP, [SET_FILTER, flags, (&raw const program).addr(), 0])
}

fn promise() {
    raw_call(PRCTL, [NO_NEW_PRIVILEGES, 1, 0, 0]).expect("PR_SET_NO_NEW_PRIVS");
}

fn ask() -> Result<i32, i32> {
    raw_call(GETPPID, [0; 4])
}

fn answer_of(run: impl FnOnce() -> bool) -> Ending {
    in_child(|| i32::from(!run())).wait()
}

fn check_filters(report: &mut Report) {
    let is_refused = answer_of(|| {
        promise();
        filter(0, GETPPID, REFUSE | EBUSY as u32) == Ok(0) && ask() == Err(EBUSY) && raw_call(GETUID, [0; 4]).is_ok()
    });
    report.check_eq(is_refused, Exit(0), "a filter refuses one call and lets the others through");
    let is_kept = answer_of(|| {
        promise();
        filter(0, GETPPID, REFUSE | EBUSY as u32).expect("a filter");
        filter(0, GETPPID, ALLOW).expect("a second one");
        in_child(|| i32::from(ask() != Err(EBUSY))).wait() == Exit(0)
    });
    report.check_eq(is_kept, Exit(0), "...also in a child, and a later filter cannot allow it again");
    let is_for_all = answer_of(|| {
        promise();
        let (sender, receiver) = std::sync::mpsc::channel();
        let other = std::thread::spawn(move || receiver.recv().is_ok() && ask() == Err(EBUSY));
        filter(ALL_THREADS, GETPPID, REFUSE | EBUSY as u32).expect("a filter");
        sender.send(()).is_ok() && other.join().expect("the thread")
    });
    report.check_eq(is_for_all, Exit(0), "...and in the other threads if it is for all");
    let is_told = answer_of(|| {
        promise();
        catch(BAD_CALL);
        filter(0, GETPPID, TRAP | 5).expect("a filter");
        let found = ask();
        let [call, error, code] = [&CALL, &ERROR, &CODE].map(|number| number.load(SeqCst));
        found == Ok(77) && (call, error, code) == (GETPPID as u32, 5, 1) && ADDRESS.load(SeqCst) == 0
    });
    report.check_eq(is_told, Exit(0), "a filter sends SIGSYS, whose handler gives the answer");
    let ending = answer_of(|| {
        promise();
        filter(0, GETPPID, END_PROCESS).expect("a filter");
        ask().is_ok()
    });
    report.check_eq(ending, Signal(BAD_CALL), "a filter ends the process");
    let bad = Program { len: 1, start: [Instruction { code: 0x20, if_true: 0, if_false: 0, value: 0 }].as_ptr() };
    let is_checked = answer_of(|| {
        promise();
        raw_call(SECCOMP, [SET_FILTER, 0, (&raw const bad).addr(), 0]) == Err(EINVAL)
            && raw_call(SECCOMP, [SET_FILTER, 0, 0, 0]) == Err(EFAULT)
    });
    report.check_eq(is_checked, Exit(0), "a filter without an end is refused");
}

fn check_calls_passed_back(report: &mut Report) {
    let is_passed = answer_of(|| {
        catch(BAD_CALL);
        raw_call(PRCTL, [PASS_CALLS_BACK, 1, 0, 0]).is_ok()
    });
    report.check_eq(is_passed, Signal(BAD_CALL), "without a choice every call comes back, also the end of the handler");
    let is_chosen = answer_of(|| {
        catch(BAD_CALL);
        let answer: i64;
        // SAFETY: the kernel only reads the choice.
        unsafe {
            asm!("syscall", inout("rax") PRCTL => answer, in("rdi") PASS_CALLS_BACK, in("rsi") 1, in("rdx") 0,
                in("r10") 0, in("r8") CHOICE.as_ptr().addr(), out("rcx") _, out("r11") _);
        }
        CHOICE.store(1, SeqCst);
        let first = ask();
        let second = ask();
        let is_noted = (CALL.load(SeqCst), CODE.load(SeqCst)) == (GETPPID as u32, 2);
        answer == 0 && first == Ok(77) && second != Ok(77) && is_noted
    });
    report.check_eq(is_chosen, Exit(0), "a program gets its own calls back when it wants to");
}

fn check_old_instruction(report: &mut Report) {
    const TRIES: [u64; 3] = [1, 20, 60];
    let is_refused = answer_of(|| {
        catch(BAD_ACCESS);
        TRIES.iter().all(|&call| {
            let answer: u64;
            // SAFETY: the kernel refuses it, and the handler goes on behind it.
            unsafe { asm!("int 0x80", inout("rax") call => answer, in("rdi") 0, in("rsi") 0, in("rdx") 0) };
            answer == 77
        })
    });
    let has_32_bit_calls = std::fs::exists("/proc/sys/abi/vsyscall32").unwrap_or(false);
    report.check(is_refused == Exit(0) || has_32_bit_calls, "int 0x80 is no way around the rights of a program");
}

pub fn lxfilter(_: &[String]) -> i32 {
    let mut report = Report::new("LXFILTER");
    check_filters(&mut report);
    check_calls_passed_back(&mut report);
    check_old_instruction(&mut report);
    report.finish()
}
