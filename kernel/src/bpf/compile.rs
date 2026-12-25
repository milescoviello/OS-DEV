use alloc::vec::Vec;

use super::{
    ADD, AND, CODE_SIZE, COUNT, COUNTS, JUMP_IF_EQUAL, JUMP_IF_NOT, LOAD_FIELD, LOAD_NUMBER, Native, OR, RETURN,
    SUBTRACT,
};
use crate::bpf::Instruction;
use crate::executable::Area;

const LONGEST_STEP: usize = 24;
const START: &[u8] = &[
    0x55, // push rbp
    0x48, 0x89, 0xE5, // mov rbp, rsp
    0x48, 0x83, 0xEC, 0x40, // sub rsp, 64
    0x31, 0xC0, // xor eax, eax
];
const LEAVE: &[u8] = &[0xC9, 0xC3];

/// A program's register lives on the stack, at this distance from `rbp`.
fn place(register: u8) -> u8 {
    (register + 1).wrapping_mul(8).wrapping_neg()
}

struct Code(Vec<u8>);

impl Code {
    fn put(&mut self, parts: &[&[u8]]) {
        parts.iter().for_each(|part| self.0.extend_from_slice(part));
    }

    fn load(&mut self, register: u8) {
        self.put(&[&[0x48, 0x8B, 0x45, place(register)]]);
    }

    fn store(&mut self, register: u8) {
        self.put(&[&[0x48, 0x89, 0x45, place(register)]]);
    }

    fn step(&mut self, step: &Instruction, counts: u64) {
        match step.op {
            LOAD_NUMBER => self.put(&[&[0x48, 0xC7, 0x45, place(step.a)], &step.imm.to_le_bytes()]),
            LOAD_FIELD => {
                self.put(&[&[0x8B, 0x47, step.imm as u8 * 4]]);
                self.store(step.a);
            }
            ADD | SUBTRACT | AND | OR => {
                let operation = match step.op {
                    ADD => 0x01,
                    SUBTRACT => 0x29,
                    AND => 0x21,
                    _ => 0x09,
                };
                self.load(step.b);
                self.put(&[&[0x48, operation, 0x45, place(step.a)]]);
            }
            JUMP_IF_EQUAL | JUMP_IF_NOT => {
                let condition = if step.op == JUMP_IF_EQUAL { 0x84 } else { 0x85 };
                self.put(&[&[0x48, 0x81, 0x7D, place(step.a)], &step.imm.to_le_bytes(), &[0x0F, condition], &[0; 4]]);
            }
            RETURN => {
                self.load(step.a);
                self.put(&[LEAVE]);
            }
            COUNT => {
                self.load(step.a);
                self.put(&[
                    &[0x25],
                    &0xFFu32.to_le_bytes(),
                    &[0x48, 0xB9],
                    &counts.to_le_bytes(),
                    &[0x48, 0xFF, 0x04, 0xC1],
                ]);
            }
            _ => {}
        }
    }
}

pub fn compile(steps: &[Instruction], counts: u64) -> Option<Vec<u8>> {
    let mut code = Code(Vec::new());
    code.0.try_reserve_exact(START.len() + 32 + (steps.len() + 1) * LONGEST_STEP).ok()?;
    code.put(&[START]);
    (0..8).for_each(|register| code.store(register));
    let mut starts = [0; super::LONGEST + 1];
    for (start, step) in starts.iter_mut().zip(steps) {
        *start = code.0.len();
        code.step(step, counts);
    }
    *starts.get_mut(steps.len())? = code.0.len();
    code.put(&[&[0xB8], &1u32.to_le_bytes(), LEAVE]);
    for (at, step) in steps.iter().enumerate() {
        if step.op == JUMP_IF_EQUAL || step.op == JUMP_IF_NOT {
            let after = starts[at + 1];
            let distance = *starts[..=steps.len()].get(at + 1 + usize::from(step.b))? as i32 - after as i32;
            code.0[after - 4..after].copy_from_slice(&distance.to_le_bytes());
        }
    }
    (code.0.len() <= CODE_SIZE).then_some(code.0)
}

/// # Safety
/// Nothing runs the area's code meanwhile, or later through a pointer from before.
pub unsafe fn into_area(steps: &[Instruction], area: &Area<CODE_SIZE>) -> Option<Native> {
    if steps.is_empty() {
        return None;
    }
    let code = compile(steps, (&raw const COUNTS).addr() as u64)?;
    // SAFETY: passed on to the caller. The bytes are a function that takes a context and returns a number.
    unsafe {
        area.write(0, &code)?;
        Some(core::mem::transmute::<*mut u8, Native>(area.start()))
    }
}
