use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::{MOST_CPUS, fpu, this};
use crate::bindings::registers;
use crate::lock::NoInterrupts;
use crate::{log, user};

const AVX: u64 = 1 << 2;
const SSE_AND_AVX_IN_USE: u8 = 0x6;
const MOST_STATE: usize = 4096;
const LEAST_STATE: usize = 832;
const LOW_HALVES: usize = 160;
const STATE_HEADER: usize = 512;
const HALF: usize = 16;

const VEX: u8 = 0xC4;
const MAP_0F38: u8 = 0x02;
const MAP_0F3A: u8 = 0x03;
const NARROW_66: u8 = 0x01;
const WIDE_66: u8 = 0x81;
const AFFINE: u8 = 0xCE;
const MULTIPLY: u8 = 0xCF;

type Vector = [u8; 2 * HALF];

#[repr(C, align(64))]
struct Area(UnsafeCell<[u8; MOST_STATE]>);

// SAFETY: each CPU uses its own area, with interrupts off.
unsafe impl Sync for Area {}

static AREAS: [Area; MOST_CPUS] = [const { Area(UnsafeCell::new([0; MOST_STATE])) }; MOST_CPUS];
static IS_REPORTED: AtomicBool = AtomicBool::new(false);

struct State<'a> {
    bytes: &'a mut [u8],
    high_halves: usize,
}

impl State<'_> {
    fn read(&self, register: usize) -> Vector {
        let mut value = [0; 2 * HALF];
        value[..HALF].copy_from_slice(&self.bytes[LOW_HALVES + register * HALF..][..HALF]);
        if self.high_halves != 0 {
            value[HALF..].copy_from_slice(&self.bytes[self.high_halves + register * HALF..][..HALF]);
        }
        value
    }

    fn write(&mut self, register: usize, value: &Vector) {
        self.bytes[LOW_HALVES + register * HALF..][..HALF].copy_from_slice(&value[..HALF]);
        if self.high_halves != 0 {
            self.bytes[self.high_halves + register * HALF..][..HALF].copy_from_slice(&value[HALF..]);
        }
    }
}

enum Operand {
    Register(usize),
    Value(Vector),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Affine { constant: u8 },
    Multiply,
}

struct Instruction {
    operation: Operation,
    destination: usize,
    source: usize,
    other: Operand,
    width: usize,
    len: u64,
}

fn general(registers: &registers, number: u8) -> u64 {
    let r = registers;
    let in_order =
        [r.rax, r.rcx, r.rdx, r.rbx, r.rsp, r.rbp, r.rsi, r.rdi, r.r8, r.r9, r.r10, r.r11, r.r12, r.r13, r.r14, r.r15];
    in_order[usize::from(number)]
}

struct Code<'a, Read> {
    registers: &'a registers,
    len: u64,
    read: Read,
}

impl<Read: FnMut(u64, &mut [u8]) -> bool> Code<'_, Read> {
    fn next<const LEN: usize>(&mut self) -> Option<[u8; LEN]> {
        let mut bytes = [0; LEN];
        let is_read = (self.read)(self.registers.rip.wrapping_add(self.len), &mut bytes);
        self.len += LEN as u64;
        is_read.then_some(bytes)
    }

    fn offset(&mut self) -> Option<u64> {
        Some(i64::from(i32::from_le_bytes(self.next()?)).cast_unsigned())
    }

    fn decode(mut self) -> Option<Instruction> {
        let [prefix, extensions, options, code] = self.next()?;
        let is_affine = match (prefix, extensions & 0x1F, options & 0x83, code) {
            (VEX, MAP_0F3A, WIDE_66, AFFINE) => true,
            (VEX, MAP_0F38, NARROW_66, MULTIPLY) => false,
            _ => return None,
        };
        let extend = |bit: u8, number: u8| if extensions & bit == 0 { number | 8 } else { number };
        let [operands] = self.next()?;
        let (mode, middle, low) = (operands >> 6, operands >> 3 & 7, operands & 7);
        let width = if options & 0x04 != 0 { 2 * HALF } else { HALF };

        let mut is_relative = false;
        let mut address = 0u64;
        if mode != 3 {
            if low == 4 {
                let [scaled] = self.next()?;
                let index = extend(0x40, scaled >> 3 & 7);
                if index != 4 {
                    address = general(self.registers, index) << (scaled >> 6);
                }
                address = address.wrapping_add(if scaled & 7 == 5 && mode == 0 {
                    self.offset()?
                } else {
                    general(self.registers, extend(0x20, scaled & 7))
                });
            } else if low == 5 && mode == 0 {
                is_relative = true;
                address = self.offset()?;
            } else {
                address = general(self.registers, extend(0x20, low));
            }
            address = address.wrapping_add(match mode {
                1 => i64::from(i8::from_le_bytes(self.next()?)).cast_unsigned(),
                2 => self.offset()?,
                _ => 0,
            });
        }
        let operation = if is_affine {
            let [constant] = self.next()?;
            Operation::Affine { constant }
        } else {
            Operation::Multiply
        };
        let other = if mode == 3 {
            Operand::Register(extend(0x20, low).into())
        } else {
            let start = if is_relative { self.registers.rip.wrapping_add(self.len) } else { 0 };
            let mut value = [0; 2 * HALF];
            if !(self.read)(start.wrapping_add(address), &mut value[..width]) {
                return None;
            }
            Operand::Value(value)
        };
        Some(Instruction {
            operation,
            destination: extend(0x80, middle).into(),
            source: usize::from(!options >> 3 & 0xF),
            other,
            width,
            len: self.len,
        })
    }
}

fn affine(source: &Vector, matrix: &Vector, constant: u8) -> Vector {
    core::array::from_fn(|at| {
        let rows = &matrix[at & !7..][..8];
        let bit = |bit: usize| (rows[7 - bit] & source[at]).count_ones() as u8 & 1;
        (0..8).fold(constant, |result, row| result ^ bit(row) << row)
    })
}

/// Modulo x^8 + x^4 + x^3 + x + 1, as in AES.
fn multiply(a: u8, b: u8) -> u8 {
    const POLYNOMIAL: u8 = 0x1B;
    let double = |value: u8| value << 1 ^ if value & 0x80 != 0 { POLYNOMIAL } else { 0 };
    let powers = core::iter::successors(Some(a), |&power| Some(double(power)));
    powers.zip(0..8).filter(|(_, bit)| b >> bit & 1 != 0).fold(0, |sum, (power, _)| sum ^ power)
}

impl Instruction {
    fn run(&self, state: &mut State) {
        let other = match self.other {
            Operand::Register(register) => state.read(register),
            Operand::Value(value) => value,
        };
        let source = state.read(self.source);
        let mut result = match self.operation {
            Operation::Affine { constant } => affine(&source, &other, constant),
            Operation::Multiply => core::array::from_fn(|at| multiply(source[at], other[at])),
        };
        result[self.width..].fill(0);
        state.write(self.destination, &result);
    }
}

/// The Linux programs on the disk image are built for a CPU with GFNI, and older CPUs refuse its instructions.
pub fn emulate(registers: &mut registers) -> bool {
    let size = fpu::state_size().max(LEAST_STATE);
    if fpu::enabled_state() & AVX == 0 || size > MOST_STATE {
        return false;
    }
    let code = Code { registers, len: 0, read: user::read };
    let Some(instruction) = code.decode() else { return false };
    {
        let _interrupts = NoInterrupts::new();
        let area = AREAS[this()].0.get();
        // SAFETY: interrupts are off, so only this CPU uses its area, which is aligned and large enough for the state.
        unsafe {
            (*area).fill(0);
            fpu::save(area.cast());
            (*area)[STATE_HEADER] |= SSE_AND_AVX_IN_USE;
            instruction.run(&mut State { bytes: &mut *area, high_halves: fpu::avx_offset() });
            fpu::restore(area.cast());
        }
    }
    if !IS_REPORTED.swap(true, Relaxed) {
        log!(
            "[vexemu] completing GFNI instructions in software -- this CPU does not implement them, and every binary \
             here is built for one that does"
        );
    }
    registers.rip += instruction.len;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

    const HIGH_HALVES: usize = 576;
    const CODE_AT: u64 = 0x1000;

    fn random_registers(rng: &mut Rng) -> registers {
        // SAFETY: the structure is plain numbers.
        let mut registers: registers = unsafe { core::mem::zeroed() };
        let r = &mut registers;
        for field in [
            &mut r.rax, &mut r.rcx, &mut r.rdx, &mut r.rbx, &mut r.rsp, &mut r.rbp, &mut r.rsi, &mut r.rdi, &mut r.r8,
            &mut r.r9, &mut r.r10, &mut r.r11, &mut r.r12, &mut r.r13, &mut r.r14, &mut r.r15,
        ] {
            *field = rng.next_u64();
        }
        r.rip = CODE_AT;
        registers
    }

    #[test]
    fn every_form_of_the_instruction_does_what_the_c_did() {
        let mut recording = Recording::open("gfni");
        let mut rng = Rng::new(11);
        for round in 0..16 {
            let mut fold = Fold::default();
            for _ in 0..500 {
                let registers = random_registers(&mut rng);
                let mut code: [u8; 12] = core::array::from_fn(|_| rng.byte());
                code[0] = VEX;
                code[1] = code[1] & 0xE0 | MAP_0F3A;
                code[2] = code[2] & 0x7C | WIDE_66;
                code[3] = AFFINE;
                let mut bytes: [u8; LEAST_STATE] = core::array::from_fn(|_| rng.byte());
                let read = |address: u64, out: &mut [u8]| {
                    let start = address.wrapping_sub(CODE_AT) as usize;
                    let Some(source) = code.get(start..start.wrapping_add(out.len())) else {
                        fold.number(address.cast_signed());
                        return false;
                    };
                    out.copy_from_slice(source);
                    true
                };
                if let Some(instruction) = (Code { registers: &registers, len: 0, read }).decode() {
                    bytes[STATE_HEADER] |= SSE_AND_AVX_IN_USE;
                    instruction.run(&mut State { bytes: &mut bytes, high_halves: HIGH_HALVES });
                    fold.number(instruction.len as i64);
                    fold.bytes(&bytes);
                }
            }
            recording.check_fold(&format!("round {round}"), &mut fold);
        }
        recording.finish();
    }

    #[test]
    fn a_matrix_in_memory_is_read_from_the_address_after_the_instruction() {
        // SAFETY: the structure is plain numbers.
        let registers = registers { rip: CODE_AT, ..unsafe { core::mem::zeroed() } };
        let code = [VEX, 0xE3, 0xF9, AFFINE, 0x05, 0x10, 0, 0, 0, 0x5A];
        let mut asked = 0;
        let read = |address: u64, out: &mut [u8]| {
            let start = (address - CODE_AT) as usize;
            match code.get(start..start + out.len()) {
                Some(source) => out.copy_from_slice(source),
                None => asked = address,
            }
            true
        };
        let instruction = (Code { registers: &registers, len: 0, read }).decode().expect("the instruction");
        assert_eq!(asked, CODE_AT + code.len() as u64 + 0x10);
        assert_eq!((instruction.len, instruction.width), (10, HALF));
        assert_eq!(instruction.operation, Operation::Affine { constant: 0x5A });
    }

    #[test]
    fn bytes_are_multiplied_as_in_aes() {
        for (a, b, product) in [(0x57, 0x83, 0xC1), (0x57, 0x13, 0xFE), (0x53, 0xCA, 1), (0x80, 2, 0x1B), (7, 0, 0)] {
            assert_eq!((multiply(a, b), multiply(b, a)), (product, product));
        }
        // SAFETY: the structure is plain numbers.
        let registers = registers { rip: CODE_AT, ..unsafe { core::mem::zeroed() } };
        for (options, width) in [(0x75, 2 * HALF), (0x71, HALF)] {
            let code = [VEX, 0x62, options, MULTIPLY, 0xCA];
            let read = |address: u64, out: &mut [u8]| {
                let start = (address - CODE_AT) as usize;
                code.get(start..start + out.len()).map(|source| out.copy_from_slice(source)).is_some()
            };
            let instruction = (Code { registers: &registers, len: 0, read }).decode().expect("the instruction");
            assert_eq!((instruction.len, instruction.width, instruction.destination), (5, width, 9));
            let mut bytes = [0xAA; LEAST_STATE];
            let mut state = State { bytes: &mut bytes, high_halves: HIGH_HALVES };
            state.write(1, &[0x57; 2 * HALF]);
            state.write(2, &[0x83; 2 * HALF]);
            instruction.run(&mut state);
            let mut expected = [0; 2 * HALF];
            expected[..width].fill(0xC1);
            assert_eq!(state.read(9), expected);
        }
    }
}
