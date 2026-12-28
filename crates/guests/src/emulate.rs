use crate::arithmetic::{
    ADJUST, CARRY, DIRECTION, OVERFLOW, PARITY, SIGN, Sum, ZERO, combine, is_met, mask, sign_extended,
};
use crate::decode::{BitChange, Instruction, Operand, Operation, State};

const RAX: usize = 0;
const RCX: usize = 1;
const RSI: usize = 6;
const RDI: usize = 7;

pub trait Memory {
    type Stop;

    fn read(&mut self, address: u64, bytes: usize) -> Result<u64, Self::Stop>;
    fn write(&mut self, address: u64, bytes: usize, value: u64) -> Result<(), Self::Stop>;
}

fn register_value(state: &State, operand: Operand, bytes: usize) -> u64 {
    match operand {
        Operand::Register(number) => state.registers[number] & mask(bytes),
        Operand::SecondByte(number) => state.registers[number] >> 8 & 0xFF,
        Operand::Number(number) => number & mask(bytes),
        Operand::Memory(_) => 0,
    }
}

/// Four bytes clear the upper half of a register. One or two leave the rest alone.
fn set_register(state: &mut State, operand: Operand, bytes: usize, value: u64) {
    match operand {
        Operand::Register(number) => {
            let kept = if bytes >= 4 { 0 } else { state.registers[number] & !mask(bytes) };
            state.registers[number] = kept | value & mask(bytes);
        }
        Operand::SecondByte(number) => {
            state.registers[number] = state.registers[number] & !0xFF00 | (value & 0xFF) << 8;
        }
        Operand::Memory(_) | Operand::Number(_) => {}
    }
}

fn read<M: Memory>(state: &State, memory: &mut M, operand: Operand, bytes: usize) -> Result<u64, M::Stop> {
    match operand {
        Operand::Memory(address) => memory.read(address, bytes),
        _ => Ok(register_value(state, operand, bytes)),
    }
}

fn write<M: Memory>(
    state: &mut State,
    memory: &mut M,
    operand: Operand,
    bytes: usize,
    value: u64,
) -> Result<(), M::Stop> {
    match operand {
        Operand::Memory(address) => memory.write(address, bytes, value & mask(bytes)),
        _ => {
            set_register(state, operand, bytes, value);
            Ok(())
        }
    }
}

/// In memory, the number of a bit can lie outside the operand and leads to another one then.
fn place_of_bit(instruction: &Instruction, number: u64) -> (Operand, u64) {
    let bits = 8 * instruction.bytes as u64;
    let operand = match (instruction.to, instruction.from) {
        (Operand::Memory(address), Operand::Register(_)) => {
            let index = sign_extended(number, instruction.bytes).cast_signed().div_euclid(bits.cast_signed());
            Operand::Memory(address.wrapping_add_signed(index * instruction.bytes as i64))
        }
        (operand, _) => operand,
    };
    (operand, number % bits)
}

fn step_register(state: &mut State, number: usize, instruction: &Instruction, by: i64) {
    let mask = mask(instruction.address_bytes);
    let moved = state.registers[number].wrapping_add_signed(by) & mask;
    let kept = if instruction.address_bytes == 2 { state.registers[number] & !mask } else { 0 };
    state.registers[number] = kept | moved;
}

/// One element at a time: a guest can be interrupted between two of them.
fn string<M: Memory>(state: &mut State, memory: &mut M, instruction: &Instruction) -> Result<(), M::Stop> {
    let bytes = instruction.bytes;
    let left = state.registers[RCX] & mask(instruction.address_bytes);
    if instruction.is_repeated && left == 0 {
        state.rip = state.rip.wrapping_add(instruction.len as u64);
        return Ok(());
    }
    let value = read(state, memory, instruction.from, bytes)?;
    write(state, memory, instruction.to, bytes, value)?;
    let by = if state.flags & DIRECTION != 0 { -(bytes as i64) } else { bytes as i64 };
    if instruction.operation != Operation::StoreString {
        step_register(state, RSI, instruction, by);
    }
    if instruction.operation != Operation::LoadString {
        step_register(state, RDI, instruction, by);
    }
    if instruction.is_repeated {
        step_register(state, RCX, instruction, -1);
    }
    if !instruction.is_repeated || left == 1 {
        state.rip = state.rip.wrapping_add(instruction.len as u64);
    }
    Ok(())
}

/// Nothing changes when the memory stops it, so that it can run again.
pub fn run<M: Memory>(state: &mut State, memory: &mut M, instruction: &Instruction) -> Result<(), M::Stop> {
    let Instruction { operation, bytes, to, from, .. } = *instruction;
    match operation {
        Operation::MoveString | Operation::StoreString | Operation::LoadString => {
            return string(state, memory, instruction);
        }
        Operation::Move => {
            let value = read(state, memory, from, bytes)?;
            write(state, memory, to, bytes, value)?;
        }
        Operation::MoveSwapped => {
            let value = read(state, memory, from, bytes)?.swap_bytes() >> (64 - 8 * bytes);
            write(state, memory, to, bytes, value)?;
        }
        Operation::Extend { from_bytes, is_signed } => {
            let value = read(state, memory, from, from_bytes)?;
            let value = if is_signed { sign_extended(value, from_bytes) } else { value };
            write(state, memory, to, bytes, value)?;
        }
        Operation::MoveIf(condition) => {
            let value = read(state, memory, from, bytes)?;
            let value = if is_met(condition, state.flags) { value } else { register_value(state, to, bytes) };
            write(state, memory, to, bytes, value)?;
        }
        Operation::SetIf(condition) => write(state, memory, to, 1, is_met(condition, state.flags).into())?,
        Operation::Combine(sum) => {
            let (a, b) = (read(state, memory, to, bytes)?, read(state, memory, from, bytes)?);
            let (result, flags) = combine(sum, a, b, bytes, state.flags);
            if sum != Sum::Compare {
                write(state, memory, to, bytes, result)?;
            }
            state.flags = flags;
        }
        Operation::Test => {
            let (a, b) = (read(state, memory, to, bytes)?, read(state, memory, from, bytes)?);
            state.flags = combine(Sum::And, a, b, bytes, state.flags).1;
        }
        Operation::Not => {
            let value = read(state, memory, to, bytes)?;
            write(state, memory, to, bytes, !value)?;
        }
        Operation::Negate => {
            let value = read(state, memory, to, bytes)?;
            let (result, flags) = combine(Sum::Subtract, 0, value, bytes, state.flags);
            write(state, memory, to, bytes, result)?;
            state.flags = flags;
        }
        Operation::Increment | Operation::Decrement => {
            let sum = if operation == Operation::Increment { Sum::Add } else { Sum::Subtract };
            let value = read(state, memory, to, bytes)?;
            let (result, flags) = combine(sum, value, 1, bytes, state.flags);
            write(state, memory, to, bytes, result)?;
            state.flags = flags & !CARRY | state.flags & CARRY;
        }
        Operation::Exchange => {
            let (there, own) = (read(state, memory, to, bytes)?, register_value(state, from, bytes));
            write(state, memory, to, bytes, own)?;
            set_register(state, from, bytes, there);
        }
        Operation::ExchangeAndAdd => {
            let (there, own) = (read(state, memory, to, bytes)?, register_value(state, from, bytes));
            let (result, flags) = combine(Sum::Add, there, own, bytes, state.flags);
            write(state, memory, to, bytes, result)?;
            set_register(state, from, bytes, there);
            state.flags = flags;
        }
        Operation::CompareAndExchange => {
            let there = read(state, memory, to, bytes)?;
            let accumulator = Operand::Register(RAX);
            let flags = combine(Sum::Compare, register_value(state, accumulator, bytes), there, bytes, state.flags).1;
            if flags & ZERO != 0 {
                let new = register_value(state, from, bytes);
                write(state, memory, to, bytes, new)?;
            } else {
                write(state, memory, to, bytes, there)?;
                set_register(state, accumulator, bytes, there);
            }
            state.flags = flags;
        }
        Operation::Bit(change) => {
            let (place, bit) = place_of_bit(instruction, register_value(state, from, bytes));
            let value = read(state, memory, place, bytes)?;
            let bit = 1 << bit;
            match change {
                BitChange::Test => {}
                BitChange::Set => write(state, memory, place, bytes, value | bit)?,
                BitChange::Reset => write(state, memory, place, bytes, value & !bit)?,
                BitChange::Complement => write(state, memory, place, bytes, value ^ bit)?,
            }
            state.flags = state.flags & !CARRY | if value & bit != 0 { CARRY } else { 0 };
        }
    }
    state.rip = state.rip.wrapping_add(instruction.len as u64);
    Ok(())
}

pub const FLAGS_OF_RESULTS: u64 = CARRY | PARITY | ADJUST | ZERO | SIGN | OVERFLOW;
