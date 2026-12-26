use alloc::vec::Vec;
use core::fmt;

use crate::printing::print;
use crate::{INT_SIZE, Library, Operator, Program, Step};

/// Nothing lies at the lowest addresses, so that a null pointer points to nothing.
pub(crate) const DATA_START: usize = 64;
const STACK: usize = 1 << 20;
const MOST_MEMORY: usize = 256 << 20;
const RETURN_TO_EXIT: i64 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    BadAddress(i64),
    DivisionByZero,
    StackOverflow,
    OutOfMemory,
}

impl fmt::Display for Fault {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::BadAddress(address) => write!(out, "there is no memory at {address:#x}"),
            Self::DivisionByZero => out.write_str("division by zero"),
            Self::StackOverflow => out.write_str("the stack is full"),
            Self::OutOfMemory => out.write_str("out of memory"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ending {
    pub code: i64,
    pub cycles: u64,
}

pub struct Machine {
    steps: Vec<Step>,
    memory: Vec<u8>,
    stack_end: usize,
    top: usize,
    frame: usize,
    at: usize,
    value: i64,
    free: Vec<[usize; 2]>,
}

impl Machine {
    pub fn new(program: Program) -> Result<Self, Fault> {
        let mut memory = program.data;
        memory.resize(memory.len().next_multiple_of(INT_SIZE), 0);
        let stack_end = memory.len();
        let mut machine = Self {
            steps: program.steps,
            memory,
            stack_end,
            top: 0,
            frame: 0,
            at: program.start,
            value: 0,
            free: Vec::new(),
        };
        machine.grow(STACK)?;
        (machine.top, machine.frame) = (machine.memory.len(), machine.memory.len());
        for word in [0, 0, RETURN_TO_EXIT] {
            machine.push(word)?;
        }
        Ok(machine)
    }

    fn grow(&mut self, len: usize) -> Result<usize, Fault> {
        let start = self.memory.len();
        let end = start.checked_add(len).filter(|&end| end <= MOST_MEMORY).ok_or(Fault::OutOfMemory)?;
        self.memory.try_reserve(len).map_err(|_| Fault::OutOfMemory)?;
        self.memory.resize(end, 0);
        Ok(start)
    }

    fn part(&mut self, address: i64, len: usize) -> Result<&mut [u8], Fault> {
        let bad = Fault::BadAddress(address);
        let start = usize::try_from(address).ok().filter(|&start| start >= DATA_START).ok_or(bad)?;
        self.memory.get_mut(start..).and_then(|rest| rest.get_mut(..len)).ok_or(bad)
    }

    fn int(&mut self, address: i64) -> Result<&mut [u8; INT_SIZE], Fault> {
        let bad = Fault::BadAddress(address);
        self.part(address, INT_SIZE)?.first_chunk_mut().ok_or(bad)
    }

    fn text(&self, address: i64) -> Result<Vec<u8>, Fault> {
        let start = usize::try_from(address).ok().filter(|&start| start >= DATA_START);
        let rest = start.and_then(|start| self.memory.get(start..)).ok_or(Fault::BadAddress(address))?;
        Ok(rest.split(|&byte| byte == 0).next().unwrap_or_default().to_vec())
    }

    fn push(&mut self, value: i64) -> Result<(), Fault> {
        self.top = self.top.checked_sub(INT_SIZE).filter(|&top| top >= self.stack_end).ok_or(Fault::StackOverflow)?;
        *self.int(self.top as i64)? = value.to_le_bytes();
        Ok(())
    }

    fn pop(&mut self) -> Result<i64, Fault> {
        let value = i64::from_le_bytes(*self.int(self.top as i64)?);
        self.top += INT_SIZE;
        Ok(value)
    }

    pub fn run(&mut self, out: &mut impl FnMut(&[u8])) -> Result<Ending, Fault> {
        let mut cycles = 0;
        loop {
            let step = self.steps[self.at];
            self.at += 1;
            cycles += 1;
            match step {
                Step::Local(place) => self.value = self.frame as i64 + place * INT_SIZE as i64,
                Step::Number(value) => self.value = value,
                Step::Jump(to) => self.at = to,
                Step::Call(to) => {
                    self.push(self.at as i64)?;
                    self.at = to;
                }
                Step::JumpIfZero(to) if self.value == 0 => self.at = to,
                Step::JumpUnlessZero(to) if self.value != 0 => self.at = to,
                Step::JumpIfZero(_) | Step::JumpUnlessZero(_) => {}
                Step::Enter(locals) => {
                    self.push(self.frame as i64)?;
                    self.frame = self.top;
                    let top = self.top.checked_sub(locals * INT_SIZE).filter(|&top| top >= self.stack_end);
                    self.top = top.ok_or(Fault::StackOverflow)?;
                }
                Step::Drop(count) => self.top += count * INT_SIZE,
                Step::Leave => self.leave()?,
                Step::LoadInt => self.value = i64::from_le_bytes(*self.int(self.value)?),
                Step::LoadChar => self.value = self.part(self.value, 1)?[0].cast_signed().into(),
                Step::StoreInt => {
                    let (address, value) = (self.pop()?, self.value);
                    *self.int(address)? = value.to_le_bytes();
                }
                Step::StoreChar => {
                    let (address, value) = (self.pop()?, self.value as i8);
                    self.part(address, 1)?[0] = value.cast_unsigned();
                    self.value = value.into();
                }
                Step::Push => self.push(self.value)?,
                Step::Combine(operator) => {
                    let first = self.pop()?;
                    self.value = combine(operator, first, self.value)?;
                }
                Step::CallLibrary(Library::Exit, count) => {
                    return Ok(Ending { code: self.argument(count, 0)?, cycles });
                }
                Step::CallLibrary(function, count) => self.value = self.call_library(function, count, out)?,
            }
        }
    }

    fn leave(&mut self) -> Result<(), Fault> {
        self.top = self.frame;
        self.frame = self.pop()? as usize;
        let to = self.pop()?;
        self.at = usize::try_from(to).ok().filter(|&at| at < self.steps.len()).ok_or(Fault::BadAddress(to))?;
        Ok(())
    }

    fn argument(&mut self, count: usize, number: usize) -> Result<i64, Fault> {
        let Some(above) = count.checked_sub(number + 1) else { return Ok(0) };
        Ok(i64::from_le_bytes(*self.int((self.top + above * INT_SIZE) as i64)?))
    }

    fn call_library(&mut self, function: Library, count: usize, out: &mut impl FnMut(&[u8])) -> Result<i64, Fault> {
        const FAILED: i64 = -1;
        let [first, second, third] = [self.argument(count, 0)?, self.argument(count, 1)?, self.argument(count, 2)?];
        let len = |len: i64| usize::try_from(len).map_err(|_| Fault::BadAddress(len));
        match function {
            Library::Open | Library::Read => return Ok(FAILED),
            Library::Close | Library::Exit => {}
            Library::Print => {
                let mut arguments = Vec::new();
                for number in 1..count {
                    arguments.push(self.argument(count, number)?);
                }
                out(&print(&self.text(first)?, arguments.into_iter(), |address| self.text(address))?);
            }
            Library::Allocate => return self.allocate(len(first)?),
            Library::Free => self.free(first)?,
            Library::Fill => {
                self.part(first, len(third)?)?.fill(second as u8);
                return Ok(first);
            }
            Library::Compare => {
                let bytes = self.part(first, len(third)?)?.to_vec();
                let others = self.part(second, len(third)?)?;
                let differs = bytes.iter().zip(others).find(|(byte, other)| byte != other);
                return Ok(differs.map_or(0, |(&byte, &mut other)| i64::from(byte) - i64::from(other)));
            }
        }
        Ok(0)
    }

    /// The size of a block lies in front of it.
    fn allocate(&mut self, len: usize) -> Result<i64, Fault> {
        let len = len.max(1).checked_next_multiple_of(INT_SIZE).ok_or(Fault::OutOfMemory)?;
        if let Some(at) = self.free.iter().position(|&[_, size]| size >= len) {
            return Ok(self.free.swap_remove(at)[0] as i64);
        }
        let start = self.grow(INT_SIZE.checked_add(len).ok_or(Fault::OutOfMemory)?)?;
        *self.int(start as i64)? = (len as i64).to_le_bytes();
        Ok((start + INT_SIZE) as i64)
    }

    fn free(&mut self, address: i64) -> Result<(), Fault> {
        if address != 0 {
            let len = i64::from_le_bytes(*self.int(address.wrapping_sub(INT_SIZE as i64))?);
            let len = usize::try_from(len).map_err(|_| Fault::BadAddress(address))?;
            self.part(address, len)?;
            self.free.push([address as usize, len]);
        }
        Ok(())
    }
}

fn combine(operator: Operator, first: i64, second: i64) -> Result<i64, Fault> {
    Ok(match operator {
        Operator::Or => first | second,
        Operator::Xor => first ^ second,
        Operator::And => first & second,
        Operator::Equal => (first == second).into(),
        Operator::NotEqual => (first != second).into(),
        Operator::Less => (first < second).into(),
        Operator::Greater => (first > second).into(),
        Operator::AtMost => (first <= second).into(),
        Operator::AtLeast => (first >= second).into(),
        Operator::ShiftLeft => first.wrapping_shl(second as u32),
        Operator::ShiftRight => first.wrapping_shr(second as u32),
        Operator::Add => first.wrapping_add(second),
        Operator::Subtract => first.wrapping_sub(second),
        Operator::Multiply => first.wrapping_mul(second),
        Operator::Divide if second != 0 => first.wrapping_div(second),
        Operator::Remainder if second != 0 => first.wrapping_rem(second),
        _ => return Err(Fault::DivisionByZero),
    })
}
