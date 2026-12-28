use crate::cpu::Registers;

pub const WORDS: usize = 55;
pub const SIZE: u64 = WORDS as u64 * 8;
pub const CONTEXT: u64 = 8;
pub const INFO: u64 = 312;
pub const CONTEXT_WORDS: usize = 38;

const FLAGS: usize = 1;
const STACK: usize = 3;
const REGISTERS: usize = 6;
const SEGMENTS: usize = 24;
const ERROR: usize = 25;
const VECTOR: usize = 26;
const OLD_MASK: usize = 27;
const FAULT_ADDRESS: usize = 28;
const FLOAT_STATE: usize = 29;
const MASK: usize = 38;
const NUMBER: usize = 39;
const CODE: usize = 40;
const DETAILS: usize = 41;

const HAS_WHOLE_FLOAT_STATE: u64 = 1 << 0;
const HAS_STACK_SEGMENT: u64 = 1 << 1;
const RESTORES_STACK_SEGMENT: u64 = 1 << 2;
const IS_ON_IT: u64 = 1;
const IS_OFF: u64 = 2;
const STACK_SEGMENT: u32 = 48;

pub struct Fault {
    pub error: u64,
    pub vector: u64,
    pub page_address: u64,
}

#[derive(Clone, Copy)]
pub enum Details {
    Fault { address: u64 },
    Call { address: u64, call: u32, number: u32 },
    Sender { who: u64, value: u64 },
}

pub struct Stack {
    pub start: u64,
    pub size: u64,
    pub is_in_use: bool,
}

pub struct Frame<'a> {
    pub returns_to: u64,
    pub registers: &'a Registers,
    pub stack: Stack,
    pub fault: Option<Fault>,
    pub mask: u64,
    pub float_state: u64,
    pub has_whole_float_state: bool,
    pub signal: u8,
    pub code: i32,
    pub details: Details,
}

/// What a handler left in its frame, which it may have changed.
pub struct Context {
    pub registers: [u64; 18],
    pub float_state: u64,
    pub mask: u64,
}

fn general(from: &Registers) -> [u64; 18] {
    let &Registers {
        r8, r9, r10, r11, r12, r13, r14, r15, rdi, rsi, rbp, rbx, rdx, rax, rcx, rsp, rip, rflags, ..
    } = from;
    [r8, r9, r10, r11, r12, r13, r14, r15, rdi, rsi, rbp, rbx, rdx, rax, rcx, rsp, rip, rflags]
}

impl Frame<'_> {
    pub fn words(&self) -> [u64; WORDS] {
        let mut words = [0; WORDS];
        words[0] = self.returns_to;
        let whole = if self.has_whole_float_state { HAS_WHOLE_FLOAT_STATE } else { 0 };
        words[FLAGS] = HAS_STACK_SEGMENT | RESTORES_STACK_SEGMENT | whole;
        let state = match self.stack {
            Stack { size: 0, .. } => IS_OFF,
            Stack { is_in_use: true, .. } => IS_ON_IT,
            _ => 0,
        };
        words[STACK..STACK + 3].copy_from_slice(&[self.stack.start, state, self.stack.size]);
        words[REGISTERS..SEGMENTS].copy_from_slice(&general(self.registers));
        words[SEGMENTS] = self.registers.cs & 0xFFFF | (self.registers.ss & 0xFFFF) << STACK_SEGMENT;
        if let Some(fault) = &self.fault {
            (words[ERROR], words[VECTOR], words[FAULT_ADDRESS]) = (fault.error, fault.vector, fault.page_address);
        }
        (words[OLD_MASK], words[FLOAT_STATE], words[MASK]) = (self.mask, self.float_state, self.mask);
        (words[NUMBER], words[CODE]) = (self.signal.into(), self.code.cast_unsigned().into());
        match self.details {
            Details::Fault { address } => words[DETAILS] = address,
            Details::Call { address, call, number } => {
                const X86_64: u64 = 0xC000_003E;
                words[NUMBER] |= u64::from(number) << 32;
                (words[DETAILS], words[DETAILS + 1]) = (address, X86_64 << 32 | u64::from(call));
            }
            Details::Sender { who, value } => (words[DETAILS], words[DETAILS + 1]) = (who, value),
        }
        words
    }
}

impl Context {
    /// The words start behind the address that the handler returned to.
    pub fn read(words: &[u64; CONTEXT_WORDS]) -> Self {
        let mut registers = [0; 18];
        registers.copy_from_slice(&words[REGISTERS - 1..SEGMENTS - 1]);
        Self { registers, float_state: words[FLOAT_STATE - 1], mask: words[MASK - 1] }
    }

    pub fn stack_pointer(&self) -> u64 {
        self.registers[15]
    }

    pub fn instruction(&self) -> u64 {
        self.registers[16]
    }

    pub fn put_into(&self, out: &mut Registers) {
        const CHANGEABLE: u64 = 1 << 18 | 1 << 16 | 1 << 11 | 1 << 10 | 1 << 8 | 1 << 7 | 1 << 6 | 1 << 4 | 1 << 2 | 1;
        const ALWAYS_SET: u64 = 0x202;
        let flags;
        [
            out.r8, out.r9, out.r10, out.r11, out.r12, out.r13, out.r14, out.r15, out.rdi, out.rsi, out.rbp, out.rbx,
            out.rdx, out.rax, out.rcx, out.rsp, out.rip, flags,
        ] = self.registers;
        out.rflags = out.rflags & !CHANGEABLE | flags & CHANGEABLE | ALWAYS_SET;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered() -> Registers {
        // SAFETY: plain numbers.
        let mut registers: Registers = unsafe { core::mem::zeroed() };
        [
            registers.r8,
            registers.r9,
            registers.r10,
            registers.r11,
            registers.r12,
            registers.r13,
            registers.r14,
            registers.r15,
            registers.rdi,
            registers.rsi,
            registers.rbp,
            registers.rbx,
            registers.rdx,
            registers.rax,
            registers.rcx,
            registers.rsp,
            registers.rip,
            registers.rflags,
        ] = core::array::from_fn(|index| 100 + index as u64);
        (registers.cs, registers.ss) = (0x33, 0x2B);
        registers
    }

    #[test]
    fn the_layout_is_the_one_that_linux_programs_read() {
        let registers = numbered();
        let words = Frame {
            returns_to: 1,
            registers: &registers,
            stack: Stack { start: 0x7000, size: 0x2000, is_in_use: true },
            fault: Some(Fault { error: 4, vector: 14, page_address: 0xBAD }),
            mask: 0xFF,
            float_state: 0x4000,
            has_whole_float_state: true,
            signal: 11,
            code: -6,
            details: Details::Fault { address: 0xBAD },
        }
        .words();
        let at = |offset: usize| words[offset / 8];
        assert_eq!((at(8), at(24), at(32), at(40)), (7, 0x7000, 1, 0x2000));
        assert_eq!(words[6..24], core::array::from_fn::<u64, 18, _>(|index| 100 + index as u64));
        assert_eq!((at(48 + 16 * 8), at(48 + 19 * 8), at(48 + 23 * 8)), (116, 4, 0x4000));
        assert_eq!(at(48 + 18 * 8), 0x002B_0000_0000_0033);
        assert_eq!((at(8 + 296), at(312), at(320), at(328)), (0xFF, 11, 0xFFFF_FFFA, 0xBAD));
    }

    #[test]
    fn what_a_handler_changed_comes_back_but_not_the_flags_of_the_kernel() {
        let registers = numbered();
        let frame = Frame {
            returns_to: 0,
            registers: &registers,
            stack: Stack { start: 0, size: 0, is_in_use: false },
            fault: None,
            mask: 6,
            float_state: 9,
            has_whole_float_state: false,
            signal: 10,
            code: -2,
            details: Details::Sender { who: 0, value: 77 },
        };
        let mut words = frame.words();
        assert_eq!((words[4], words[42]), (2, 77));
        words[22] = 0x40_0000;
        words[23] = u64::MAX;
        let context = Context::read(words[1..1 + CONTEXT_WORDS].first_chunk().unwrap());
        let mut out = numbered();
        out.rflags = 0x202;
        context.put_into(&mut out);
        assert_eq!((out.r8, out.rsp, out.rip, context.mask, context.float_state), (100, 115, 0x40_0000, 6, 9));
        assert_eq!(out.rflags, 0x0005_0FD7 & !(1 << 9) | 0x202);
    }
}
