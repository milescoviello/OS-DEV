use alloc::vec::Vec;
use core::arch::asm;
use core::arch::x86_64::__cpuid_count;
use core::hint::black_box;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use ulib::process::{Fork, fork, promise_only, wait_for};
use ulib::system::*;
use ulib::{files, program};

use super::process_test::{in_child, start};
use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("unveil: only some paths are left", paths_are_hidden),
    ("pledge: a broken promise ends the program", broken_promise_ends),
    ("seccomp: another process answers calls", calls_are_answered),
    ("seccomp: a filter refuses a call or ends the process", filter_decides),
    ("call counter: a filter counts calls", filter_counts),
    ("ptrace: memory, registers and steps", process_is_traced),
    ("descriptor tables: hidden, if the CPU can do that", tables_are_hidden),
];

#[derive(Clone, Copy)]
pub struct Instruction(pub u8, pub u8, pub u8, pub i32);

pub const LOAD: u8 = 1;
pub const LOAD_CONTEXT: u8 = 2;
pub const JUMP_UNLESS_EQUAL: u8 = 8;
pub const RETURN: u8 = 9;
const JUMP_IF_EQUAL: u8 = 7;
const COUNT: u8 = 10;

pub fn encoded(filter: &[Instruction]) -> Vec<u8> {
    let bytes = filter.iter().flat_map(|&Instruction(operation, a, b, number)| {
        let [c, d, e, f] = number.to_le_bytes();
        [operation, a, b, 0, c, d, e, f]
    });
    bytes.collect()
}

fn paths_are_hidden() -> Outcome {
    let code = in_child(|| {
        unveil(Name(b"/tmp"), Name(b"rw"));
        unveil(Name(b""), Name(b""));
        let can_use = files::write("/tmp/sb.txt", b"inside") && files::read_start("/tmp/sb.txt", 8).is_some();
        let is_hidden = files::read_start("README.TXT", 8).is_none();
        i32::from(!can_use) + 2 * i32::from(!is_hidden)
    })?;
    check(code & 1 == 0, "the visible path does not work")?;
    check(code & 2 == 0, "a hidden path can be read")
}

fn broken_promise_ends() -> Outcome {
    const FILE: &str = "/tmp/pledge.txt";
    let kept = in_child(|| {
        promise_only("stdio");
        promise_only("stdio wpath");
        0
    })?;
    check(kept == 0, "a kept promise ended the program")?;
    let broken = in_child(|| {
        promise_only("stdio");
        promise_only("stdio wpath");
        files::write(FILE, b"must not exist");
        0
    })?;
    check(broken != 0, "a broken promise did not end the program")?;
    check(files::read_start(FILE, 8).is_none(), "the file was written")
}

fn calls_are_answered() -> Outcome {
    const FILE: &str = "/tmp/watched.txt";
    match expect(fork(), "child")? {
        Fork::Child => {
            watch_call(CALL_TO_WRITE_A_FILE);
            let refused = files::write(FILE, b"data");
            let accepted = files::write(FILE, b"data");
            program::exit((refused || !accepted).into())
        }
        Fork::Parent { child } => {
            let mut call = [0; 4];
            for answer in [-1, 4] {
                check(wait_for_watched_call(child, &mut call) == Some(1), "no call to answer")?;
                check(call[0] == CALL_TO_WRITE_A_FILE.into(), "the wrong call")?;
                answer_watched_call(child, 0, answer);
            }
            check(wait_for(child) == Some(0), "the child got other answers")?;
            check(files::read_start(FILE, 8).is_none(), "the call took place")
        }
    }
}

fn filter_decides() -> Outcome {
    const FILTER_REFUSED: i32 = 2;
    let try_with = |decision: u32| {
        in_child(|| {
            let filter = [
                Instruction(LOAD, 1, 0, SECCOMP_RET_ALLOW as i32),
                Instruction(LOAD_CONTEXT, 0, 0, 0),
                Instruction(JUMP_IF_EQUAL, 0, 1, CALL_TO_WRITE_A_FILE as i32),
                Instruction(RETURN, 1, 0, 0),
                Instruction(LOAD, 1, 0, decision as i32),
                Instruction(RETURN, 1, 0, 0),
            ];
            if filter_calls(&encoded(&filter)).is_none() {
                return FILTER_REFUSED;
            }
            let is_written = files::write("/tmp/filtered", b"x");
            (is_written || process_id().is_none()).into()
        })
    };
    check(try_with(SECCOMP_RET_DENY)? == 0, "it does not refuse the call, or refuses all")?;
    check(!(0..=FILTER_REFUSED).contains(&try_with(SECCOMP_RET_KILL)?), "it does not end the process")
}

fn filter_counts() -> Outcome {
    let filter = [
        Instruction(LOAD_CONTEXT, 0, 0, 0),
        Instruction(COUNT, 0, 0, 0),
        Instruction(LOAD, 1, 0, 1),
        Instruction(RETURN, 1, 0, 0),
    ];
    check(count_calls(&encoded(&filter)).is_some(), "it was refused")?;
    let before = calls_seen(CALL_FOR_PROCESS_ID);
    (0..5).for_each(|_| _ = process_id());
    let after = calls_seen(CALL_FOR_PROCESS_ID);
    count_calls(&[]);
    check(before.zip(after).is_some_and(|(before, after)| after >= before + 5), "calls are missing")
}

fn process_is_traced() -> Outcome {
    static WORD: AtomicU64 = AtomicU64::new(111);
    let child = start(|| {
        offer_to_trace();
        raise(SIGSTOP);
        if black_box(&WORD).load(Relaxed) == 222 { 7 } else { 8 }
    })?;
    let place = WORD.as_ptr().addr() as u64;
    check(wait_for_stop(child) == Some(SIGSTOP.into()), "it did not stop")?;
    check(word_of(child, place) == Some(111), "its memory cannot be read")?;
    set_word_of(child, place, 222);
    check(word_of(child, place) == Some(222), "its memory cannot be changed")?;
    let registers = expect(registers_of(child), "registers")?;
    check(set_registers_of(child, &registers).is_some(), "its registers cannot be changed")?;
    step(child);
    check(wait_for_stop(child) == Some(SIGTRAP.into()), "it did not stop after a step")?;
    go_on(child);
    check(wait_for(child) == Some(7), "it does not see the change")
}

fn tables_are_hidden() -> Outcome {
    const EXTENDED_FEATURES: u32 = 7;
    const CAN_HIDE_TABLES: u32 = 1 << 2;
    const COULD_READ: i32 = 42;
    let can_hide = __cpuid_count(EXTENDED_FEATURES, 0).ecx & CAN_HIDE_TABLES != 0;
    let code = in_child(|| {
        let mut table = [0_u8; 10];
        // SAFETY: the instruction writes 10 bytes.
        unsafe { asm!("sgdt [{}]", in(reg) &raw mut table, options(nostack)) };
        black_box(table);
        COULD_READ
    })?;
    check((code != COULD_READ) == can_hide, "a program can read them")
}
