use alloc::sync::Arc;
use alloc::vec::Vec;

use super::errors::*;
use super::{Arguments, calls};
use crate::cpu::Registers;
use crate::lock::Lock;
use crate::processes::capabilities::Capability::Administer;
use crate::processes::{Process, identity, threads};
use crate::task::{self, PassesBack, Task};
use crate::{log, signals, user};

const BAD_CALL: i32 = 31;
const KILL: i32 = 9;
const X86_64: u32 = 0xC000_003E;
const MEMORY: usize = 16;

const STRICT: u64 = 1;
const FILTER: u64 = 2;

const ALLOW: u32 = 0x7FFF_0000;
const LOG: u32 = 0x7FFC_0000;
const TRACE: u32 = 0x7FF0_0000;
const REFUSE: u32 = 0x0005_0000;
const TRAP: u32 = 0x0003_0000;
const END_THREAD: u32 = 0;
const END_PROCESS: u32 = 0x8000_0000;
const ACTION: u32 = 0xFFFF_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instruction {
    code: u16,
    if_true: u8,
    if_false: u8,
    value: u32,
}

struct Program(Vec<Instruction>);

#[derive(Clone)]
struct Filters {
    programs: Vec<Arc<Program>>,
    are_strict: bool,
}

/// Not in the tasks, because a thread can change those of all others in its process.
static OWN: Lock<Vec<(usize, Arc<Filters>)>> = Lock::new(Vec::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operand {
    Value,
    Index,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Load(usize),
    LoadValue,
    LoadMemory,
    LoadIndexValue,
    LoadIndexMemory,
    Store,
    StoreIndex,
    Calculate(u16, Operand),
    Negate,
    Jump,
    JumpIf(u16, Operand),
    ReturnValue,
    ReturnResult,
    ToIndex,
    FromIndex,
}

const WORDS: usize = 16;

fn step(instruction: Instruction) -> Option<Step> {
    const LEN: u32 = WORDS as u32 * 4;
    let Instruction { code, value, .. } = instruction;
    let operand = if code & 0x08 != 0 { Operand::Index } else { Operand::Value };
    let has_place = (value as usize) < MEMORY;
    Some(match code {
        0x20 if value.is_multiple_of(4) && value < LEN => Step::Load(value as usize / 4),
        0x00 | 0x80 => Step::LoadValue,
        0x60 if has_place => Step::LoadMemory,
        0x01 | 0x81 => Step::LoadIndexValue,
        0x61 if has_place => Step::LoadIndexMemory,
        0x02 if has_place => Step::Store,
        0x03 if has_place => Step::StoreIndex,
        0x34 if value == 0 => return None,
        0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C | 0x44 | 0x4C | 0x54 | 0x5C | 0x64 | 0x6C | 0x74
        | 0x7C | 0xA4 | 0xAC => Step::Calculate(code & 0xF0, operand),
        0x84 => Step::Negate,
        0x05 => Step::Jump,
        0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D | 0x45 | 0x4D => Step::JumpIf(code & 0xF0, operand),
        0x06 => Step::ReturnValue,
        0x16 => Step::ReturnResult,
        0x07 => Step::ToIndex,
        0x87 => Step::FromIndex,
        _ => return None,
    })
}

fn calculate(operation: u16, left: u32, right: u32) -> Option<u32> {
    Some(match operation {
        0x00 => left.wrapping_add(right),
        0x10 => left.wrapping_sub(right),
        0x20 => left.wrapping_mul(right),
        0x30 => left.checked_div(right)?,
        0x40 => left | right,
        0x50 => left & right,
        0x60 => left.checked_shl(right).unwrap_or(0),
        0x70 => left.checked_shr(right).unwrap_or(0),
        _ => left ^ right,
    })
}

fn is_true(comparison: u16, left: u32, right: u32) -> bool {
    match comparison {
        0x10 => left == right,
        0x20 => left > right,
        0x30 => left >= right,
        _ => left & right != 0,
    }
}

impl Program {
    /// All jumps go forward, so a program that passes ends.
    fn check(instructions: Vec<Instruction>) -> Option<Self> {
        let is_right = |(at, instruction): (usize, &Instruction)| {
            let furthest = match step(*instruction)? {
                Step::Jump => usize::try_from(instruction.value).ok()?,
                Step::JumpIf(..) => instruction.if_true.max(instruction.if_false).into(),
                _ => return Some(()),
            };
            (furthest < instructions.len() - at - 1).then_some(())
        };
        instructions.iter().enumerate().try_for_each(|(at, instruction)| is_right((at, instruction)))?;
        let last = step(*instructions.last()?)?;
        matches!(last, Step::ReturnValue | Step::ReturnResult).then_some(Self(instructions))
    }

    fn run(&self, words: &[u32; WORDS]) -> u32 {
        let (mut result, mut index, mut memory, mut at) = (0_u32, 0_u32, [0_u32; MEMORY], 0);
        while let Some(&instruction) = self.0.get(at) {
            at += 1;
            let value = instruction.value;
            let Some(step) = step(instruction) else { break };
            let of = |operand| if operand == Operand::Value { value } else { index };
            match step {
                Step::Load(word) => result = words[word],
                Step::LoadValue => result = if instruction.code == 0x80 { WORDS as u32 * 4 } else { value },
                Step::LoadMemory => result = memory[value as usize],
                Step::LoadIndexValue => index = if instruction.code == 0x81 { WORDS as u32 * 4 } else { value },
                Step::LoadIndexMemory => index = memory[value as usize],
                Step::Store => memory[value as usize] = result,
                Step::StoreIndex => memory[value as usize] = index,
                Step::Calculate(operation, operand) => match calculate(operation, result, of(operand)) {
                    Some(new) => result = new,
                    None => return END_THREAD,
                },
                Step::Negate => result = result.wrapping_neg(),
                Step::Jump => at += value as usize,
                Step::JumpIf(comparison, operand) => {
                    let is_true = is_true(comparison, result, of(operand));
                    at += usize::from(if is_true { instruction.if_true } else { instruction.if_false });
                }
                Step::ReturnValue => return value,
                Step::ReturnResult => return result,
                Step::ToIndex => index = result,
                Step::FromIndex => result = index,
            }
        }
        END_PROCESS
    }
}

fn words_of(registers: &Registers) -> [u32; WORDS] {
    let halves = |value: u64| [value as u32, (value >> 32) as u32];
    let mut words = [0; WORDS];
    (words[0], words[1]) = (registers.rax as u32, X86_64);
    let values =
        [registers.rip, registers.rdi, registers.rsi, registers.rdx, registers.r10, registers.r8, registers.r9];
    words[2..].copy_from_slice(values.map(halves).as_flattened());
    words
}

fn ask(programs: &[Arc<Program>], words: &[u32; WORDS]) -> u32 {
    let strictness = |answer: &u32| (answer & ACTION).cast_signed();
    programs.iter().rev().map(|program| program.run(words)).min_by_key(strictness).unwrap_or(ALLOW)
}

fn of(task: *const Task) -> Option<Arc<Filters>> {
    OWN.lock().iter().find(|(owner, _)| *owner == task.addr()).map(|(_, filters)| filters.clone())
}

fn give(task: *mut Task, filters: Arc<Filters>) -> Option<()> {
    let mut own = OWN.lock();
    let before = match own.iter_mut().find(|(owner, _)| *owner == task.addr()) {
        Some((_, before)) => Some(core::mem::replace(before, filters)),
        None => {
            own.try_reserve(1).ok()?;
            own.push((task.addr(), filters));
            None
        }
    };
    drop(own);
    drop(before);
    Some(())
}

pub fn forget(task: *const Task) {
    let mut own = OWN.lock();
    let gone = own.iter().position(|(owner, _)| *owner == task.addr()).map(|index| own.swap_remove(index));
    drop(own);
    drop(gone);
}

pub fn inherit(from: *const Task, to: *mut Task) -> Option<()> {
    of(from).map_or(Some(()), |filters| give(to, filters))
}

pub enum Verdict {
    Runs,
    Answers(u64),
    IsOver,
}

fn end(registers: &Registers, signal: i32) -> ! {
    let call = registers.rax as usize;
    log!("[linux] call {call} ({}) is forbidden for this program, which ends", super::names::name(call));
    match Process::current() {
        Some(process) => process.end_by_signal(signal),
        None => task::exit(),
    }
}

fn send(registers: &mut Registers, code: i32, number: u32) -> Verdict {
    if !signals::deliver_for_call(registers, BAD_CALL, code, number) {
        end(registers, BAD_CALL);
    }
    Verdict::IsOver
}

fn filter(process: Process, filters: &Filters, registers: &mut Registers) -> Verdict {
    const FILTERED: i32 = 1;
    const MOST: u32 = 4095;
    let answer = ask(&filters.programs, &words_of(registers));
    let data = answer & !ACTION;
    match answer & ACTION {
        ALLOW | LOG => Verdict::Runs,
        REFUSE => Verdict::Answers(u64::from(data.min(MOST)).wrapping_neg()),
        TRACE => Verdict::Answers(ENOSYS.word()),
        TRAP => send(registers, FILTERED, data),
        END_THREAD if process.has_more_threads() && !filters.are_strict => threads::exit(),
        _ => end(registers, if filters.are_strict { KILL } else { BAD_CALL }),
    }
}

fn is_passed_back(own: PassesBack, registers: &Registers) -> bool {
    if !own.is_on || registers.rip.wrapping_sub(own.start) < own.len {
        return false;
    }
    let mut choice = [1];
    if own.selector != 0 && !user::read(own.selector, &mut choice) || choice[0] > 1 {
        end(registers, BAD_CALL);
    }
    choice == [1]
}

pub fn judge(process: Process, registers: &mut Registers) -> Verdict {
    const PASSED_BACK: i32 = 2;
    if is_passed_back(task::passes_back(), registers) {
        return send(registers, PASSED_BACK, 0);
    }
    if !process.has_filters() {
        return Verdict::Runs;
    }
    of(task::current()).map_or(Verdict::Runs, |filters| filter(process, &filters, registers))
}

fn read_program(a: &Arguments, at: usize) -> Result<Program, Errno> {
    const LONGEST: usize = 4096;
    const SIZE: usize = 8;
    let [len, start] = a.read::<[u64; 2]>(at)?;
    let len = usize::from(len as u16);
    if !(1..=LONGEST).contains(&len) {
        return Err(EINVAL);
    }
    let bytes = user::input(start, len * SIZE).ok_or(EFAULT)?;
    let mut instructions = Vec::new();
    instructions.try_reserve_exact(len).map_err(|_| ENOMEM)?;
    instructions.extend(bytes.as_chunks::<SIZE>().0.iter().map(|&[a, b, if_true, if_false, value @ ..]| Instruction {
        code: u16::from_le_bytes([a, b]),
        if_true,
        if_false,
        value: u32::from_le_bytes(value),
    }));
    Program::check(instructions).ok_or(EINVAL)
}

fn strict() -> Result<Program, Errno> {
    const CALLS: [u32; 4] = [0, 1, 60, 15];
    let instruction = |code, if_true, value| Instruction { code, if_true, if_false: 0, value };
    let mut instructions = Vec::new();
    instructions.try_reserve_exact(CALLS.len() + 3).map_err(|_| ENOMEM)?;
    instructions.push(instruction(0x20, 0, 0));
    instructions.extend((0..).zip(CALLS).map(|(index, call)| instruction(0x15, CALLS.len() as u8 - index, call)));
    instructions.extend([instruction(0x06, 0, END_PROCESS), instruction(0x06, 0, ALLOW)]);
    Program::check(instructions).ok_or(EINVAL)
}

fn add(process: Process, program: Program, are_strict: bool, for_all_threads: bool) -> Result<(), Errno> {
    const MOST_INSTRUCTIONS: usize = 32768;
    let own = task::current();
    let before = of(own);
    let old = before.as_ref().map_or(&[][..], |filters| &filters.programs);
    if old.iter().map(|program| program.0.len() + 4).sum::<usize>() + program.0.len() > MOST_INSTRUCTIONS {
        return Err(ENOMEM);
    }
    let mut programs = Vec::new();
    programs.try_reserve_exact(old.len() + 1).map_err(|_| ENOMEM)?;
    programs.extend(old.iter().cloned());
    programs.push(Arc::new(program));
    let new = Arc::new(Filters { programs, are_strict });
    process.set_has_filters();
    if for_all_threads {
        return threads::for_each(process, |task| give(task, new.clone())).ok_or(ENOMEM);
    }
    give(own, new).ok_or(ENOMEM)
}

fn restrict(a: &Arguments, mode: u64, flags: u64, at: usize) -> Result<(), Errno> {
    const ALL_THREADS: u64 = 1;
    const LOGS: u64 = 2;
    const MAY_SPECULATE: u64 = 4;
    let process = a.process()?;
    match mode {
        STRICT if flags == 0 => add(process, strict()?, true, false),
        FILTER if flags & !(ALL_THREADS | LOGS | MAY_SPECULATE) == 0 => {
            let program = read_program(a, at)?;
            if !identity::of(process).never_gains && !identity::can(process, Administer) {
                return Err(EACCES);
            }
            add(process, program, false, flags & ALL_THREADS != 0)
        }
        _ => Err(EINVAL),
    }
}

pub fn restrict_by_option(a: &Arguments) -> Result<(), Errno> {
    restrict(a, a.word(1), 0, 2)
}

pub fn mode_of(task: *const Task) -> u64 {
    of(task).map_or(0, |filters| if filters.are_strict { STRICT } else { FILTER })
}

fn seccomp(a: &Arguments) -> Result<(), Errno> {
    const SET_STRICT: u64 = 0;
    const SET_FILTER: u64 = 1;
    const IS_ACTION_KNOWN: u64 = 2;
    match (a.word(0), a.word(1)) {
        (SET_STRICT, flags) if a.word(2) == 0 => restrict(a, STRICT, flags, 2),
        (SET_FILTER, flags) => restrict(a, FILTER, flags, 2),
        (IS_ACTION_KNOWN, 0) => match a.read::<i32>(2)?.cast_unsigned() {
            ALLOW | LOG | TRACE | REFUSE | TRAP | END_THREAD | END_PROCESS => Ok(()),
            _ => Err(EOPNOTSUPP),
        },
        _ => Err(EINVAL),
    }
}

pub fn pass_back(a: &Arguments) -> Result<(), Errno> {
    let [start, len, selector] = [2, 3, 4].map(|at| a.word(at));
    let own = match a.word(1) {
        0 if start | len | selector == 0 => PassesBack::default(),
        1 if start == 0 || start.checked_add(len).is_some_and(|end| end > start) => {
            PassesBack { is_on: true, start, len, selector }
        }
        _ => return Err(EINVAL),
    };
    task::pass_back(own);
    Ok(())
}

calls! {
    seccomp 317 |a| => seccomp(a)?;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(instructions: &[(u16, u8, u8, u32)]) -> Option<Program> {
        let instruction = |&(code, if_true, if_false, value)| Instruction { code, if_true, if_false, value };
        Program::check(instructions.iter().map(instruction).collect())
    }

    fn answer(instructions: &[(u16, u8, u8, u32)], words: [u32; WORDS]) -> u32 {
        program(instructions).unwrap().run(&words)
    }

    #[test]
    fn a_program_calculates() {
        let mut words = [0; WORDS];
        (words[0], words[4]) = (39, 7);
        let by_call = [(0x20, 0, 0, 0), (0x15, 0, 1, 39), (0x06, 0, 0, REFUSE | 1), (0x06, 0, 0, ALLOW)];
        assert_eq!(answer(&by_call, words), REFUSE | 1);
        assert_eq!(answer(&by_call, [0; WORDS]), ALLOW);
        let sum =
            [(0x20, 0, 0, 16), (0x02, 0, 0, 3), (0x61, 0, 0, 3), (0x04, 0, 0, 5), (0x2C, 0, 0, 0), (0x16, 0, 0, 0)];
        assert_eq!(answer(&sum, words), 84);
        assert_eq!(answer(&[(0x81, 0, 0, 0), (0x87, 0, 0, 0), (0x74, 0, 0, 40), (0x16, 0, 0, 0)], words), 0);
        assert_eq!(answer(&[(0x00, 0, 0, 9), (0x3C, 0, 0, 0), (0x16, 0, 0, 0)], words), END_THREAD);
    }

    #[test]
    fn a_program_that_could_leave_its_code_or_data_is_refused() {
        let last = (0x06, 0, 0, ALLOW);
        for wrong in [
            &[][..],
            &[(0x20, 0, 0, 0)],
            &[(0x20, 0, 0, 64), last],
            &[(0x20, 0, 0, 2), last],
            &[(0x05, 0, 0, 1), last],
            &[(0x05, 0, 0, u32::MAX), last],
            &[(0x15, 1, 0, 0), last],
            &[(0x60, 0, 0, 16), last],
            &[(0x34, 0, 0, 0), last],
            &[(0x28, 0, 0, 0), last],
        ] {
            assert!(program(wrong).is_none(), "{wrong:?}");
        }
        assert!(program(&[(0x05, 0, 0, 0), last]).is_some());
    }

    #[test]
    fn the_strictest_answer_counts() {
        let programs =
            [REFUSE | 1, ALLOW, REFUSE | 2, LOG].map(|value| Arc::new(program(&[(0x06, 0, 0, value)]).unwrap()));
        assert_eq!(ask(&programs, &[0; WORDS]), REFUSE | 2);
        assert_eq!(ask(&programs[1..2], &[0; WORDS]), ALLOW);
        let strict = strict().unwrap();
        let of_call = |call| strict.run(&core::array::from_fn(|index| if index == 0 { call } else { 0 }));
        assert_eq!([0, 1, 60, 15, 2, 39].map(of_call), [ALLOW, ALLOW, ALLOW, ALLOW, END_PROCESS, END_PROCESS]);
    }
}
