mod compile;
mod selftest;

use alloc::vec::Vec;
use core::ffi::{c_uint, c_ulong, c_void};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub use selftest::run as test;

use crate::executable::Area;
use crate::lock::Lock;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Instruction {
    pub op: u8,
    pub a: u8,
    pub b: u8,
    pub _pad: u8,
    pub imm: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Packet {
    pub dir: u32,
    pub proto: u32,
    pub sport: u32,
    pub dport: u32,
    pub len: u32,
}

const LOAD_NUMBER: u8 = 1;
const LOAD_FIELD: u8 = 2;
const ADD: u8 = 3;
const SUBTRACT: u8 = 4;
const AND: u8 = 5;
const OR: u8 = 6;
const JUMP_IF_EQUAL: u8 = 7;
const JUMP_IF_NOT: u8 = 8;
const RETURN: u8 = 9;
const COUNT: u8 = 10;

const LONGEST: usize = 64;
const REGISTERS: usize = 8;
const FIELDS: i32 = 5;
const COUNTERS: usize = 256;
const CODE_SIZE: usize = 2048;
const PASS: i64 = 1;
const DROP: i64 = 0;

static COUNTS: [AtomicU64; COUNTERS] = [const { AtomicU64::new(0) }; COUNTERS];

#[unsafe(link_section = ".jitexec")]
static FILTER_CODE: Area<CODE_SIZE> = Area::new();
#[unsafe(link_section = ".jitexec")]
static TRACE_CODE: Area<CODE_SIZE> = Area::new();

static FILTER: Lock<Program> = Lock::new(Program::new(&FILTER_CODE));
static TRACE: Lock<Program> = Lock::new(Program::new(&TRACE_CODE));

type Native = unsafe extern "C" fn(*const Packet) -> i64;

struct Program {
    code: [Instruction; LONGEST],
    len: usize,
    native: Option<Native>,
    area: &'static Area<CODE_SIZE>,
    runs: u64,
    drops: u64,
}

pub fn is_valid(code: &[Instruction]) -> bool {
    let is_valid_at = |(at, step): (usize, &Instruction)| {
        let has_register = usize::from(step.a) < REGISTERS;
        has_register
            && match step.op {
                LOAD_NUMBER | RETURN | COUNT => true,
                LOAD_FIELD => (0..FIELDS).contains(&step.imm),
                ADD..=OR => usize::from(step.b) < REGISTERS,
                JUMP_IF_EQUAL | JUMP_IF_NOT => at + 1 + usize::from(step.b) <= code.len(),
                _ => false,
            }
    };
    (1..=LONGEST).contains(&code.len())
        && code.iter().enumerate().all(is_valid_at)
        && code.iter().any(|step| step.op == RETURN)
}

/// Jumps only go forward, so a valid program ends.
fn interpret(code: &[Instruction], context: &Packet) -> i64 {
    let mut registers = [0i64; REGISTERS];
    let mut at = 0;
    while let Some(step) = code.get(at) {
        at += 1;
        let (a, b) = (usize::from(step.a) % REGISTERS, usize::from(step.b));
        let value = registers[a];
        let other = registers[b % REGISTERS];
        match step.op {
            LOAD_NUMBER => registers[a] = step.imm.into(),
            LOAD_FIELD => registers[a] = field(context, step.imm).into(),
            ADD => registers[a] = value.wrapping_add(other),
            SUBTRACT => registers[a] = value.wrapping_sub(other),
            AND => registers[a] = value & other,
            OR => registers[a] = value | other,
            JUMP_IF_EQUAL if value == i64::from(step.imm) => at += b,
            JUMP_IF_NOT if value != i64::from(step.imm) => at += b,
            RETURN => return value,
            COUNT => {
                COUNTS[value as usize % COUNTERS].fetch_add(1, Relaxed);
            }
            _ => {}
        }
    }
    PASS
}

fn field(context: &Packet, number: i32) -> u32 {
    match number {
        0 => context.dir,
        1 => context.proto,
        2 => context.sport,
        3 => context.dport,
        _ => context.len,
    }
}

impl Program {
    const fn new(area: &'static Area<CODE_SIZE>) -> Self {
        let empty = Instruction { op: 0, a: 0, b: 0, _pad: 0, imm: 0 };
        Self { code: [empty; LONGEST], len: 0, native: None, area, runs: 0, drops: 0 }
    }

    fn code(&self) -> &[Instruction] {
        &self.code[..self.len]
    }

    fn load(&mut self, code: &[Instruction]) -> bool {
        if !code.is_empty() && !is_valid(code) {
            return false;
        }
        self.code[..code.len()].copy_from_slice(code);
        self.len = code.len();
        self.runs = 0;
        self.drops = 0;
        // SAFETY: this program owns the area, and nothing runs it while `self` is borrowed.
        self.native = unsafe { compile::into_area(self.code(), self.area) }.filter(|&native| self.agrees(native));
        true
    }

    /// The compiled code runs in the kernel, so it has to prove itself against the interpreter first.
    fn agrees(&self, native: Native) -> bool {
        const SAMPLES: [[u32; 5]; 6] = [
            [0, 0, 0, 0, 0],
            [1, 1, 80, 80, 64],
            [0, 6, 1234, 443, 1500],
            [1, 17, 53, 53, 512],
            [0, 1, 22, 22, 98],
            [1, 6, 0, 65535, 9000],
        ];
        SAMPLES.into_iter().all(|[dir, proto, sport, dport, len]| {
            let context = Packet { dir, proto, sport, dport, len };
            // SAFETY: the code was compiled from a valid program, which only reads its context and counts.
            unsafe { native(&raw const context) == interpret(self.code(), &context) }
        })
    }

    fn run(&mut self, context: &Packet) -> i64 {
        if self.len == 0 {
            return PASS;
        }
        self.runs += 1;
        let result = match self.native {
            // SAFETY: as in `agrees`.
            Some(native) => unsafe { native(context) },
            None => interpret(self.code(), context),
        };
        self.drops += u64::from(result == DROP);
        result
    }
}

/// # Safety
/// `code` points to `size` bytes.
unsafe fn steps<'a>(code: *const c_void, size: c_ulong) -> Option<&'a [Instruction]> {
    let size = size as usize;
    let is_whole = size.is_multiple_of(size_of::<Instruction>()) && code.cast::<Instruction>().is_aligned();
    // SAFETY: passed on to the caller, and every bit pattern is an instruction.
    is_whole.then(|| unsafe { slice_of(code.cast(), size / size_of::<Instruction>()) })
}

/// # Safety
/// `start` points to `len` instructions, or `len` is zero.
unsafe fn slice_of<'a>(start: *const Instruction, len: usize) -> &'a [Instruction] {
    // SAFETY: passed on to the caller.
    if len == 0 { &[] } else { unsafe { core::slice::from_raw_parts(start, len) } }
}

fn load_trace(code: &[Instruction]) -> bool {
    let is_loaded = TRACE.lock().load(code);
    if is_loaded {
        COUNTS.iter().for_each(|count| count.store(0, Relaxed));
    }
    is_loaded
}

pub fn load(code: &[u8]) -> bool {
    // SAFETY: the pointer and the length are those of the slice.
    let code = unsafe { steps(code.as_ptr().cast(), code.len() as c_ulong) };
    code.is_some_and(|code| FILTER.lock().load(code))
}

pub fn run(code: &[Instruction], context: &Packet) -> i64 {
    interpret(code, context)
}

pub fn copy(code: &[u8]) -> Option<Vec<Instruction>> {
    let (parts, rest) = code.as_chunks::<{ size_of::<Instruction>() }>();
    let mut copy = Vec::new();
    (rest.is_empty() && copy.try_reserve_exact(parts.len()).is_ok()).then_some(())?;
    // SAFETY: an instruction is plain numbers of this size.
    copy.extend(parts.iter().map(|part| unsafe { part.as_ptr().cast::<Instruction>().read_unaligned() }));
    Some(copy)
}

/// Without any code the counting stops.
pub fn load_trace_of(code: &[u8]) -> bool {
    copy(code).is_some_and(|code: Vec<_>| load_trace(&code))
}

pub fn trace_call(call: u64, [a, b, c]: [u64; 3]) {
    let mut trace = TRACE.lock();
    if trace.len > 0 {
        trace.run(&Packet { dir: call as u32, proto: a as u32, sport: b as u32, dport: c as u32, len: 0 });
    }
}

pub fn counts() -> impl Iterator<Item = (usize, u64)> {
    COUNTS.iter().map(|count| count.load(Relaxed)).enumerate()
}

pub fn has_filter() -> bool {
    FILTER.lock().len > 0
}

pub fn filter(context: &Packet) -> bool {
    FILTER.lock().run(context) != DROP
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let (filter, trace) = (FILTER.lock(), TRACE.lock());
    match filter.len {
        0 => writeln!(out, "program: (none -- write bytecode to /bpf)")?,
        len => writeln!(out, "program: {len} instructions")?,
    }
    writeln!(out, "runs:    {}\ndrops:   {}", filter.runs, filter.drops)?;
    match trace.len {
        0 => writeln!(out, "trace:   (none)")?,
        len => writeln!(out, "trace:   {len} instructions, {} runs", trace.runs)?,
    }
    write!(out, "map:    ")?;
    for (at, count) in COUNTS.iter().map(|count| count.load(Relaxed)).enumerate().filter(|(_, count)| *count != 0) {
        write!(out, " [{at}]={count}")?;
    }
    writeln!(out)
}

pub fn bpf_map_get(at: c_uint) -> u64 {
    COUNTS[at as usize % COUNTERS].load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

    #[test]
    fn programs_are_checked_run_and_compiled_as_by_the_c() {
        let mut recording = Recording::open("filter");
        let mut rng = Rng::new(41);
        for round in 0..20 {
            let mut fold = Fold::default();
            let mut valid = 0;
            for _ in 0..500 {
                let len = 1 + rng.below(20);
                let mut code = Vec::new();
                for at in 0..len {
                    let op = if at + 1 == len {
                        RETURN
                    } else {
                        let limit = if rng.below(20) == 0 { 12 } else { 10 };
                        1 + rng.below(limit) as u8
                    };
                    let limit = if rng.below(40) == 0 { 10 } else { 8 };
                    let a = rng.below(limit) as u8;
                    let b = rng.below(8) as u8;
                    let imm = if op == LOAD_FIELD { rng.below(5) as i32 } else { rng.below(200) as i32 - 50 };
                    code.push(Instruction { op, a, b, _pad: 0, imm });
                }
                fold.number(i64::from(is_valid(&code)));
                if !is_valid(&code) {
                    continue;
                }
                valid += 1;
                for _ in 0..4 {
                    let [dir, proto, sport, dport, len] = [2, 18, 100, 100, 1500].map(|limit| rng.below(limit) as u32);
                    fold.number(interpret(&code, &Packet { dir, proto, sport, dport, len }));
                }
                fold.bytes(&compile::compile(&code, 0).expect("room"));
            }
            assert!(valid > 100, "too few valid programs");
            COUNTS.iter().for_each(|count| fold.number(count.load(Relaxed) as i64));
            recording.check_fold(&format!("round {round}"), &mut fold);
        }
        recording.finish();
    }
}
