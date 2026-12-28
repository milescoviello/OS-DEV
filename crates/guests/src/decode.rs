use crate::arithmetic::{Sum, sign_extended};

pub const MOST_BYTES: usize = 15;

const RSP: usize = 4;
const RBP: usize = 5;
const FS: usize = 4;
const GS: usize = 5;
const DS: usize = 3;
const SS: usize = 2;
const ES: usize = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Bits16,
    Bits32,
    Bits64,
}

#[derive(Clone, Debug)]
pub struct State {
    pub registers: [u64; 16],
    pub rip: u64,
    pub flags: u64,
    pub bases_of_es_cs_ss_ds_fs_gs: [u64; 6],
    pub mode: Mode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operand {
    Register(usize),
    SecondByte(usize),
    Memory(u64),
    Number(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitChange {
    Test,
    Set,
    Reset,
    Complement,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Move,
    Extend { from_bytes: usize, is_signed: bool },
    MoveIf(u8),
    SetIf(u8),
    MoveSwapped,
    Combine(Sum),
    Test,
    Not,
    Negate,
    Increment,
    Decrement,
    Exchange,
    ExchangeAndAdd,
    CompareAndExchange,
    Bit(BitChange),
    MoveString,
    StoreString,
    LoadString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub operation: Operation,
    pub bytes: usize,
    pub address_bytes: usize,
    pub to: Operand,
    pub from: Operand,
    pub is_repeated: bool,
    pub len: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Undecoded {
    IsCutOff,
    IsUnknown,
}
use Undecoded::*;

#[derive(Clone, Copy)]
struct Prefixes {
    has_operand_size: bool,
    has_address_size: bool,
    is_repeated: bool,
    segment: Option<usize>,
    rex: u8,
}

struct Place {
    register: usize,
    operand: Operand,
    is_relative: bool,
}

struct Reader<'a> {
    state: &'a State,
    code: &'a [u8],
    at: usize,
    prefixes: Prefixes,
    operand_bytes: usize,
    address_bytes: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Result<u8, Undecoded> {
        let byte = *self.code.get(self.at).ok_or(IsCutOff)?;
        self.at += 1;
        Ok(byte)
    }

    fn number(&mut self, bytes: usize) -> Result<u64, Undecoded> {
        (0..bytes).try_fold(0, |number, at| Ok(number | u64::from(self.byte()?) << (8 * at)))
    }

    fn signed(&mut self, bytes: usize) -> Result<u64, Undecoded> {
        Ok(sign_extended(self.number(bytes)?, bytes))
    }

    /// An operand of eight bytes has a number of four in the instruction.
    fn immediate(&mut self, bytes: usize) -> Result<Operand, Undecoded> {
        Ok(Operand::Number(self.signed(bytes.min(4))?))
    }

    fn is_64_bit(&self) -> bool {
        self.state.mode == Mode::Bits64
    }

    fn read_prefixes(&mut self) -> Result<u8, Undecoded> {
        loop {
            let byte = self.byte()?;
            match byte {
                0x66 => self.prefixes.has_operand_size = true,
                0x67 => self.prefixes.has_address_size = true,
                0xF2 | 0xF3 => self.prefixes.is_repeated = true,
                0xF0 => {}
                0x26 | 0x2E | 0x36 | 0x3E if self.is_64_bit() => {}
                0x26 | 0x2E | 0x36 | 0x3E => self.prefixes.segment = Some(usize::from(byte >> 3 & 3)),
                0x64 | 0x65 => self.prefixes.segment = Some(usize::from(byte - 0x60)),
                0x40..=0x4F if self.is_64_bit() => {
                    self.prefixes.rex = byte;
                    return self.byte();
                }
                _ => return Ok(byte),
            }
        }
    }

    fn set_sizes(&mut self) {
        let Prefixes { has_operand_size, has_address_size, rex, .. } = self.prefixes;
        (self.operand_bytes, self.address_bytes) = match self.state.mode {
            Mode::Bits16 => (if has_operand_size { 4 } else { 2 }, if has_address_size { 4 } else { 2 }),
            Mode::Bits32 => (if has_operand_size { 2 } else { 4 }, if has_address_size { 2 } else { 4 }),
            Mode::Bits64 => (
                if rex & 8 != 0 {
                    8
                } else if has_operand_size {
                    2
                } else {
                    4
                },
                if has_address_size { 4 } else { 8 },
            ),
        };
    }

    fn extension(&self, bit: u8) -> usize {
        usize::from(self.prefixes.rex >> bit & 1) << 3
    }

    fn register_operand(&self, number: usize, bytes: usize) -> Operand {
        if bytes == 1 && self.prefixes.rex == 0 && (4..8).contains(&number) {
            Operand::SecondByte(number - 4)
        } else {
            Operand::Register(number)
        }
    }

    fn linear(&self, offset: u64, usual_segment: usize) -> u64 {
        let segment = self.prefixes.segment.unwrap_or(usual_segment);
        let offset = offset & crate::arithmetic::mask(self.address_bytes);
        if self.is_64_bit() {
            let base = if matches!(segment, FS | GS) { self.state.bases_of_es_cs_ss_ds_fs_gs[segment] } else { 0 };
            offset.wrapping_add(base)
        } else {
            offset.wrapping_add(self.state.bases_of_es_cs_ss_ds_fs_gs[segment]) & 0xFFFF_FFFF
        }
    }

    fn place_16(&mut self, form: u8, low: usize) -> Result<Operand, Undecoded> {
        const BX: usize = 3;
        const SI: usize = 6;
        const DI: usize = 7;
        let registers = &self.state.registers;
        let (offset, segment) = match low {
            0 => (registers[BX].wrapping_add(registers[SI]), DS),
            1 => (registers[BX].wrapping_add(registers[DI]), DS),
            2 => (registers[RBP].wrapping_add(registers[SI]), SS),
            3 => (registers[RBP].wrapping_add(registers[DI]), SS),
            4 => (registers[SI], DS),
            5 => (registers[DI], DS),
            6 if form == 0 => return Ok(Operand::Memory(self.number(2).map(|offset| self.linear(offset, DS))?)),
            6 => (registers[RBP], SS),
            _ => (registers[BX], DS),
        };
        let more = if form == 0 { 0 } else { self.signed(form.into())? };
        Ok(Operand::Memory(self.linear(offset.wrapping_add(more), segment)))
    }

    fn place_32(&mut self, form: u8, low: usize) -> Result<(Operand, bool), Undecoded> {
        let (mut offset, mut segment) = (0, DS);
        let mut has_base = true;
        let mut base = low | self.extension(0);
        if low == RSP {
            let scale = self.byte()?;
            let index = usize::from(scale >> 3 & 7) | self.extension(1);
            if index != RSP {
                offset = self.state.registers[index] << (scale >> 6);
            }
            base = usize::from(scale & 7) | self.extension(0);
        }
        let is_relative = low == RBP && form == 0 && self.is_64_bit();
        if base & 7 == RBP && form == 0 {
            has_base = false;
        }
        if has_base {
            offset = offset.wrapping_add(self.state.registers[base]);
            segment = if matches!(base, RSP | RBP) { SS } else { DS };
        }
        let more = match form {
            0 if !has_base => self.signed(4)?,
            0 => 0,
            1 => self.signed(1)?,
            _ => self.signed(4)?,
        };
        Ok((Operand::Memory(self.linear(offset.wrapping_add(more), segment)), is_relative))
    }

    fn place(&mut self, bytes: usize) -> Result<Place, Undecoded> {
        let byte = self.byte()?;
        let (form, low) = (byte >> 6, usize::from(byte & 7));
        let register = usize::from(byte >> 3 & 7);
        let (operand, is_relative) = if form == 3 {
            (self.register_operand(low | self.extension(0), bytes), false)
        } else if self.address_bytes == 2 {
            (self.place_16(form, low)?, false)
        } else {
            self.place_32(form, low)?
        };
        Ok(Place { register, operand, is_relative })
    }

    fn string(&self, operation: Operation, bytes: usize) -> (Operation, usize, Operand, Operand, bool) {
        const RSI: usize = 6;
        const RDI: usize = 7;
        let source = Operand::Memory(self.linear(self.state.registers[RSI], DS));
        let target = Operand::Memory(
            Reader { prefixes: Prefixes { segment: None, ..self.prefixes }, code: self.code, ..*self }
                .linear(self.state.registers[RDI], ES),
        );
        let accumulator = Operand::Register(0);
        match operation {
            Operation::MoveString => (operation, bytes, target, source, false),
            Operation::StoreString => (operation, bytes, target, accumulator, false),
            _ => (operation, bytes, accumulator, source, false),
        }
    }

    fn one_byte(&mut self, code: u8) -> Result<(Operation, usize, Operand, Operand, bool), Undecoded> {
        use Operation::*;
        let bytes = if code & 1 == 0 { 1 } else { self.operand_bytes };
        let with_register = |reader: &mut Self, operation, takes_memory: bool| {
            let place = reader.place(bytes)?;
            let register = reader.register_operand(place.register | reader.extension(2), bytes);
            let (to, from) = if takes_memory { (register, place.operand) } else { (place.operand, register) };
            Ok((operation, bytes, to, from, place.is_relative))
        };
        match code {
            0x00..=0x3F if code & 7 < 4 => {
                with_register(self, Combine(Sum::IN_ORDER[usize::from(code >> 3)]), code & 2 != 0)
            }
            0x63 if self.is_64_bit() => {
                let place = self.place(4)?;
                let register = Operand::Register(place.register | self.extension(2));
                let operation = Extend { from_bytes: 4, is_signed: true };
                Ok((operation, self.operand_bytes, register, place.operand, place.is_relative))
            }
            0x80 | 0x81 | 0x83 => {
                let place = self.place(bytes)?;
                let number = self.immediate(if code == 0x81 { bytes } else { 1 })?;
                Ok((Combine(Sum::IN_ORDER[place.register]), bytes, place.operand, number, place.is_relative))
            }
            0x84 | 0x85 => with_register(self, Test, false),
            0x86 | 0x87 => with_register(self, Exchange, false),
            0x88..=0x8B => with_register(self, Move, code & 2 != 0),
            0xA0..=0xA3 => {
                let offset = self.number(self.address_bytes)?;
                let memory = Operand::Memory(self.linear(offset, DS));
                let accumulator = Operand::Register(0);
                let (to, from) = if code & 2 == 0 { (accumulator, memory) } else { (memory, accumulator) };
                Ok((Move, bytes, to, from, false))
            }
            0xA4 | 0xA5 => Ok(self.string(MoveString, bytes)),
            0xAA | 0xAB => Ok(self.string(StoreString, bytes)),
            0xAC | 0xAD => Ok(self.string(LoadString, bytes)),
            0xC6 | 0xC7 => {
                let place = self.place(bytes)?;
                let number = self.immediate(bytes)?;
                if place.register != 0 {
                    Err(IsUnknown)
                } else {
                    Ok((Move, bytes, place.operand, number, place.is_relative))
                }
            }
            0xF6 | 0xF7 | 0xFE | 0xFF => {
                let place = self.place(bytes)?;
                let (operation, from) = match (code >> 3 & 1, place.register) {
                    (0, 0 | 1) => (Test, self.immediate(bytes)?),
                    (0, 2) => (Not, Operand::Number(0)),
                    (0, 3) => (Negate, Operand::Number(0)),
                    (1, 0) => (Increment, Operand::Number(1)),
                    (1, 1) => (Decrement, Operand::Number(1)),
                    _ => return Err(IsUnknown),
                };
                Ok((operation, bytes, place.operand, from, place.is_relative))
            }
            _ => Err(IsUnknown),
        }
    }

    fn two_bytes(&mut self, code: u8) -> Result<(Operation, usize, Operand, Operand, bool), Undecoded> {
        use Operation::*;
        let bytes = if code & 1 == 0 { 1 } else { self.operand_bytes };
        let with_register = |reader: &mut Self, operation, bytes, bytes_in_memory, takes_memory: bool| {
            let place = reader.place(bytes_in_memory)?;
            let register = reader.register_operand(place.register | reader.extension(2), bytes);
            let (to, from) = if takes_memory { (register, place.operand) } else { (place.operand, register) };
            Ok((operation, bytes, to, from, place.is_relative))
        };
        let whole = self.operand_bytes;
        let bit = |code: u8| {
            Bit([BitChange::Test, BitChange::Set, BitChange::Reset, BitChange::Complement][usize::from(code & 3)])
        };
        match code {
            0x38 => {
                let third = self.byte()?;
                if !matches!(third, 0xF0 | 0xF1) || self.prefixes.is_repeated {
                    return Err(IsUnknown);
                }
                with_register(self, MoveSwapped, whole, whole, third == 0xF0)
            }
            0x40..=0x4F => with_register(self, MoveIf(code & 0xF), whole, whole, true),
            0x90..=0x9F => with_register(self, SetIf(code & 0xF), 1, 1, false),
            0xA3 | 0xAB | 0xB3 | 0xBB => with_register(self, bit(code >> 3), whole, whole, false),
            0xB0 | 0xB1 => with_register(self, CompareAndExchange, bytes, bytes, false),
            0xB6 | 0xB7 | 0xBE | 0xBF => {
                let from_bytes = if code & 1 == 0 { 1 } else { 2 };
                with_register(self, Extend { from_bytes, is_signed: code & 8 != 0 }, whole, from_bytes, true)
            }
            0xBA => {
                let place = self.place(whole)?;
                let number = u64::from(self.byte()?) % (8 * whole as u64);
                let is_known = place.register >= 4;
                let operation = bit(place.register as u8);
                if is_known {
                    Ok((operation, whole, place.operand, Operand::Number(number), place.is_relative))
                } else {
                    Err(IsUnknown)
                }
            }
            0xC0 | 0xC1 => with_register(self, ExchangeAndAdd, bytes, bytes, false),
            0xC3 => with_register(self, Move, whole, whole, false),
            _ => Err(IsUnknown),
        }
    }
}

pub fn decode(state: &State, code: &[u8]) -> Result<Instruction, Undecoded> {
    let prefixes =
        Prefixes { has_operand_size: false, has_address_size: false, is_repeated: false, segment: None, rex: 0 };
    let code = &code[..code.len().min(MOST_BYTES)];
    let mut reader = Reader { state, code, at: 0, prefixes, operand_bytes: 0, address_bytes: 0 };
    let first = reader.read_prefixes()?;
    reader.set_sizes();
    let (operation, bytes, mut to, mut from, is_relative) = if first == 0x0F {
        let second = reader.byte()?;
        reader.two_bytes(second)?
    } else {
        reader.one_byte(first)?
    };
    let len = reader.at;
    if is_relative {
        let next = state.rip.wrapping_add(len as u64);
        for operand in [&mut to, &mut from] {
            if let Operand::Memory(address) = operand {
                *address = address.wrapping_add(next);
            }
        }
    }
    let is_string = matches!(operation, Operation::MoveString | Operation::StoreString | Operation::LoadString);
    let is_repeated = is_string && reader.prefixes.is_repeated;
    Ok(Instruction { operation, bytes, address_bytes: reader.address_bytes, to, from, is_repeated, len })
}
