use alloc::vec::Vec;

use crate::library::nth;
use crate::machine::Machine;
use crate::parser::push;
use crate::value::Value;
use crate::{Eval, Host, Stop, number};

const HEX: &[u8] = b"0123456789ABCDEF";
const UNRESERVED: &[u8] = b"-_.!~*'()";
const RESERVED: &[u8] = b";,/?:@&=+$#";

impl<H: Host> Machine<H> {
    fn encoded(&mut self, value: Value, also_kept: &[u8]) -> Eval {
        let text = self.as_text(value)?;
        let mut encoded = Vec::new();
        for &byte in self.heap.text(text) {
            if byte.is_ascii_alphanumeric() || UNRESERVED.contains(&byte) || also_kept.contains(&byte) {
                push(&mut encoded, byte)?;
            } else {
                encoded.try_reserve(3).map_err(|_| Stop::OutOfMemory)?;
                encoded.extend([b'%', HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]]);
            }
        }
        self.heap.string(&encoded).map(Value::String)
    }

    pub fn encode_uri(&mut self, arguments: &[Value]) -> Eval {
        self.encoded(nth(arguments, 0), RESERVED)
    }

    pub fn encode_uri_component(&mut self, arguments: &[Value]) -> Eval {
        self.encoded(nth(arguments, 0), b"")
    }

    pub fn decode_uri(&mut self, arguments: &[Value]) -> Eval {
        let text = self.as_text(nth(arguments, 0))?;
        let mut rest = self.heap.text(text);
        let mut decoded = Vec::new();
        while let [byte, after @ ..] = rest {
            let digits = match after {
                [high, low, ..] if *byte == b'%' => number::digit(*high, 16).zip(number::digit(*low, 16)),
                _ => None,
            };
            push(&mut decoded, digits.map_or(*byte, |(high, low)| high * 16 + low))?;
            rest = &after[if digits.is_some() { 2 } else { 0 }..];
        }
        self.heap.string(&decoded).map(Value::String)
    }
}
