use alloc::format;
use alloc::vec::Vec;

use super::heap::{Content, Value};
use super::{Error, Machine, Result};
use crate::code::Code;

const STORE: u8 = 0x70;
const ADD: u8 = 0x72;
const JOIN: u8 = 0x73;
const SUBTRACT: u8 = 0x74;
const INCREMENT: u8 = 0x75;
const DECREMENT: u8 = 0x76;
const MULTIPLY: u8 = 0x77;
const DIVIDE: u8 = 0x78;
const SHIFT_LEFT: u8 = 0x79;
const SHIFT_RIGHT: u8 = 0x7A;
const AND: u8 = 0x7B;
const NAND: u8 = 0x7C;
const OR: u8 = 0x7D;
const NOR: u8 = 0x7E;
const XOR: u8 = 0x7F;
const NOT: u8 = 0x80;
const HIGHEST_BIT: u8 = 0x81;
const LOWEST_BIT: u8 = 0x82;
const JOIN_RESOURCES: u8 = 0x84;
const REMAINDER: u8 = 0x85;
const MATCH: u8 = 0x89;
const BOTH: u8 = 0x90;
const EITHER: u8 = 0x91;
const NEITHER: u8 = 0x92;
const EQUAL: u8 = 0x93;
const GREATER: u8 = 0x94;
const LESS: u8 = 0x95;
const TO_BUFFER: u8 = 0x96;
const TO_DECIMAL: u8 = 0x97;
const TO_HEX: u8 = 0x98;
const TO_INTEGER: u8 = 0x99;
const TO_TEXT: u8 = 0x9C;
const COPY: u8 = 0x9D;
const MIDDLE: u8 = 0x9E;

const FROM_DECIMAL_DIGITS: u8 = 0x28;
const TO_DECIMAL_DIGITS: u8 = 0x29;

const END_OF_RESOURCES: [u8; 2] = [0x79, 0];

/// With `0x` in front the digits are hexadecimal, and without it, too, as far as firmware is concerned.
pub fn integer_in_text(text: &[u8]) -> u64 {
    let digits = text.strip_prefix(b"0x").or_else(|| text.strip_prefix(b"0X")).unwrap_or(text);
    let digits = digits.iter().map_while(|&byte| char::from(byte).to_digit(16)).take(16);
    digits.fold(0, |value, digit| value << 4 | u64::from(digit))
}

fn matches(operator: u8, own: u64, other: u64) -> bool {
    match operator {
        0 => true,
        1 => own == other,
        2 => own <= other,
        3 => own < other,
        4 => own >= other,
        _ => own > other,
    }
}

impl<'a> Machine<'_, 'a> {
    pub fn operate(&mut self, operation: u8, code: &mut Code<'a>) -> Result<Value> {
        match operation {
            STORE | COPY => {
                let value = self.term(code)?;
                let value = if let Value::Name(_) = value { self.resolved(value)? } else { value };
                let target = self.target(code)?;
                self.store_to(target, value)?;
                Ok(value)
            }
            INCREMENT | DECREMENT => {
                let target = self.target(code)?.ok_or(Error::NotAValue)?;
                let before = self.load(target)?;
                let before = self.integer(before)?;
                let after = if operation == INCREMENT { before.wrapping_add(1) } else { before.wrapping_sub(1) };
                let after = Value::Integer(self.cut(after));
                self.store(target, after)?;
                Ok(after)
            }
            NEITHER => Ok(Value::Integer((self.integer_term(code)? == 0).into())),
            DIVIDE => {
                let (a, b) = (self.integer_term(code)?, self.integer_term(code)?);
                let (rest, quotient) = (a.checked_rem(b).ok_or(Error::DividedByZero)?, a / b);
                let target = self.target(code)?;
                self.store_to(target, Value::Integer(rest))?;
                let target = self.target(code)?;
                self.store_to(target, Value::Integer(quotient))?;
                Ok(Value::Integer(quotient))
            }
            NOT | HIGHEST_BIT | LOWEST_BIT => {
                let value = self.integer_term(code)?;
                let result = match operation {
                    NOT => !value,
                    HIGHEST_BIT => (64 - value.leading_zeros()).into(),
                    _ if value == 0 => 0,
                    _ => (value.trailing_zeros() + 1).into(),
                };
                self.finish(code, Value::Integer(self.cut(result)))
            }
            ADD | SUBTRACT | MULTIPLY | SHIFT_LEFT..=XOR | REMAINDER => self.calculate(operation, code),
            BOTH | EITHER => {
                let (a, b) = (self.integer_term(code)? != 0, self.integer_term(code)? != 0);
                Ok(Value::Integer(if operation == BOTH { a && b } else { a || b }.into()))
            }
            EQUAL | GREATER | LESS => self.compare(operation, code),
            JOIN => self.join(code),
            JOIN_RESOURCES => self.join_resources(code),
            MATCH => self.search(code),
            TO_BUFFER | TO_DECIMAL | TO_HEX | TO_INTEGER => self.convert(operation, code),
            TO_TEXT => {
                let bytes = self.bytes_term(code)?;
                let most = self.integer_term(code)? as usize;
                let len = bytes.iter().position(|&byte| byte == 0).unwrap_or(bytes.len()).min(most);
                let text = Value::Text(self.heap.bytes_of(&bytes[..len])?);
                self.finish(code, text)
            }
            MIDDLE => {
                let whole = self.term(code)?;
                let whole = self.followed(whole)?;
                let bytes = self.bytes_of(whole)?;
                let (start, len) = (self.integer_term(code)? as usize, self.integer_term(code)? as usize);
                let part = bytes.get(start..).unwrap_or_default();
                let id = self.heap.bytes_of(&part[..part.len().min(len)])?;
                self.finish(code, if matches!(whole, Value::Text(_)) { Value::Text(id) } else { Value::Buffer(id) })
            }
            _ => Err(Error::Operation(operation, 0)),
        }
    }

    fn finish(&mut self, code: &mut Code<'a>, value: Value) -> Result<Value> {
        let target = self.target(code)?;
        self.store_to(target, value)?;
        Ok(value)
    }

    fn bytes_term(&mut self, code: &mut Code<'a>) -> Result<Vec<u8>> {
        let value = self.term(code)?;
        self.bytes_of(value)
    }

    fn calculate(&mut self, operation: u8, code: &mut Code<'a>) -> Result<Value> {
        let (a, b) = (self.integer_term(code)?, self.integer_term(code)?);
        let value = match operation {
            ADD => a.wrapping_add(b),
            SUBTRACT => a.wrapping_sub(b),
            MULTIPLY => a.wrapping_mul(b),
            SHIFT_LEFT => a.wrapping_shl(b as u32),
            SHIFT_RIGHT => a.wrapping_shr(b as u32),
            AND => a & b,
            NAND => !(a & b),
            OR => a | b,
            NOR => !(a | b),
            XOR => a ^ b,
            _ => a.checked_rem(b).ok_or(Error::DividedByZero)?,
        };
        self.finish(code, Value::Integer(self.cut(value)))
    }

    fn compare(&mut self, operation: u8, code: &mut Code<'a>) -> Result<Value> {
        let (a, b) = (self.term(code)?, self.term(code)?);
        let a = self.followed(a)?;
        let order = if matches!(a, Value::Integer(_) | Value::None) {
            self.integer(a)?.cmp(&self.integer(b)?)
        } else {
            self.bytes_of(a)?.cmp(&self.bytes_of(b)?)
        };
        let is_true = match operation {
            EQUAL => order.is_eq(),
            GREATER => order.is_gt(),
            _ => order.is_lt(),
        };
        Ok(Value::Integer(is_true.into()))
    }

    fn join(&mut self, code: &mut Code<'a>) -> Result<Value> {
        let (a, b) = (self.term(code)?, self.term(code)?);
        let (a, b) = (self.followed(a)?, self.followed(b)?);
        let is_text = matches!(a, Value::Text(_));
        let len = |value| match value {
            Value::Integer(_) if !self.has_long_integers => 4,
            Value::Integer(_) => 8,
            _ => usize::MAX,
        };
        let (len_a, len_b) = (len(a), len(b));
        let mut bytes = self.bytes_of(a)?;
        bytes.truncate(len_a);
        let more = match b {
            Value::Integer(value) if is_text => format!("{value:X}").into_bytes(),
            _ => {
                let mut more = self.bytes_of(b)?;
                more.truncate(len_b);
                more
            }
        };
        bytes.try_reserve(more.len()).map_err(|_| Error::NoMemory)?;
        bytes.extend(more);
        let id = self.heap.add(Content::Bytes(bytes))?;
        self.finish(code, if is_text { Value::Text(id) } else { Value::Buffer(id) })
    }

    fn join_resources(&mut self, code: &mut Code<'a>) -> Result<Value> {
        let (mut bytes, more) = (self.bytes_term(code)?, self.bytes_term(code)?);
        bytes.truncate(bytes.len().saturating_sub(END_OF_RESOURCES.len()));
        bytes.try_reserve(more.len() + END_OF_RESOURCES.len()).map_err(|_| Error::NoMemory)?;
        bytes.extend_from_slice(&more[..more.len().saturating_sub(END_OF_RESOURCES.len())]);
        bytes.extend(END_OF_RESOURCES);
        let id = self.heap.add(Content::Bytes(bytes))?;
        self.finish(code, Value::Buffer(id))
    }

    fn search(&mut self, code: &mut Code<'a>) -> Result<Value> {
        let package = self.term(code)?;
        let Value::Package(id) = self.followed(package)? else { return Err(Error::NotAValue) };
        let first = code.next().ok_or(Error::BadCode)?;
        let first_value = self.integer_term(code)?;
        let second = code.next().ok_or(Error::BadCode)?;
        let second_value = self.integer_term(code)?;
        let start = self.integer_term(code)? as usize;
        for index in start..self.heap.values(id).len() {
            let value = self.heap.values(id)[index];
            let value = self.resolved(value)?;
            let Ok(own) = self.integer(value) else { continue };
            if matches(first, own, first_value) && matches(second, own, second_value) {
                return Ok(Value::Integer(index as u64));
            }
        }
        Ok(Value::Integer(self.cut(u64::MAX)))
    }

    fn convert(&mut self, operation: u8, code: &mut Code<'a>) -> Result<Value> {
        let value = self.term(code)?;
        let value = self.followed(value)?;
        let result = match (operation, value) {
            (TO_INTEGER, _) => Value::Integer(self.integer(value)?),
            (TO_BUFFER, Value::Buffer(_)) | (TO_DECIMAL | TO_HEX, Value::Text(_)) => value,
            (TO_BUFFER, _) => {
                let mut bytes = self.bytes_of(value)?;
                if matches!(value, Value::Text(_)) {
                    bytes.push(0);
                }
                Value::Buffer(self.heap.add(Content::Bytes(bytes))?)
            }
            (_, Value::Integer(value)) => {
                let text = if operation == TO_HEX { format!("0x{value:X}") } else { format!("{value}") };
                Value::Text(self.heap.bytes_of(text.as_bytes())?)
            }
            _ => {
                let bytes = self.bytes_of(value)?;
                let mut text = Vec::new();
                for (index, byte) in bytes.iter().enumerate() {
                    let comma = if index == 0 { "" } else { "," };
                    let part =
                        if operation == TO_HEX { format!("{comma}0x{byte:02X}") } else { format!("{comma}{byte}") };
                    text.try_reserve(part.len()).map_err(|_| Error::NoMemory)?;
                    text.extend(part.into_bytes());
                }
                Value::Text(self.heap.add(Content::Bytes(text))?)
            }
        };
        self.finish(code, result)
    }

    pub fn operate_extended(&mut self, operation: u8, code: &mut Code<'a>) -> Result<Value> {
        const DIGITS: u32 = 16;
        let from =
            |value: u64| (0..DIGITS).rev().fold(0u64, |sum, digit| sum.wrapping_mul(10) + (value >> (digit * 4) & 15));
        let to = |value: u64| {
            (0..DIGITS).fold((value, 0), |(rest, sum), digit| (rest / 10, sum | (rest % 10) << (digit * 4))).1
        };
        match operation {
            FROM_DECIMAL_DIGITS => {
                let value = from(self.integer_term(code)?);
                self.finish(code, Value::Integer(self.cut(value)))
            }
            TO_DECIMAL_DIGITS => {
                let value = to(self.integer_term(code)?);
                self.finish(code, Value::Integer(self.cut(value)))
            }
            _ => Err(Error::Operation(crate::code::EXTENDED, operation)),
        }
    }
}
