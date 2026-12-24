pub mod array;
pub mod bytes;
pub mod clone;
pub mod collections;
pub mod date;
pub mod element;
pub mod globals;
pub mod json;
pub mod math;
pub mod network;
pub mod object;
pub mod page;
pub mod promise;
pub mod regex;
pub mod string;
pub mod timers;
pub mod uri;

use crate::machine::Machine;
use crate::value::Value;
use crate::{Host, Stop};

pub fn nth(arguments: &[Value], at: usize) -> Value {
    arguments.get(at).copied().unwrap_or(Value::Undefined)
}

pub fn first_two(arguments: &[Value]) -> (Value, Value) {
    (nth(arguments, 0), nth(arguments, 1))
}

impl<H: Host> Machine<H> {
    pub fn position_from_start(&mut self, value: Value, default: usize, len: usize) -> Result<usize, Stop> {
        if matches!(value, Value::Undefined) {
            return Ok(default);
        }
        Ok(usize::try_from(self.as_int(value)?).unwrap_or(0).min(len))
    }

    pub fn position(&mut self, value: Value, default: usize, len: usize) -> Result<usize, Stop> {
        if matches!(value, Value::Undefined) {
            return Ok(default);
        }
        let at = self.as_int(value)?;
        let from_end = if at < 0 { len } else { 0 };
        Ok(from_end.saturating_add_signed(at as isize).min(len))
    }

    pub fn range(&mut self, start: Value, end: Value, len: usize) -> Result<core::ops::Range<usize>, Stop> {
        let start = self.position(start, 0, len)?;
        let end = self.position(end, len, len)?;
        Ok(start..end.max(start))
    }

    pub fn index(&mut self, value: Value, len: usize) -> Result<Option<usize>, Stop> {
        let at = crate::number::to_int_or_zero(self.as_number(value)?);
        let from_end = if at < 0 { len } else { 0 };
        Ok(from_end.checked_add_signed(at as isize).filter(|&at| at < len))
    }
}
