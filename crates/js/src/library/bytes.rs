use alloc::vec::Vec;

use crate::heap::{Kind, ObjectId, Str, copy};
use crate::library::{first_two, nth};
use crate::machine::Machine;
use crate::native::Native;
use crate::parser::push;
use crate::value::Value;
use crate::{Eval, Host, Stop, names, number};

const MAX_LENGTH: f64 = (1 << 24) as f64;

impl<H: Host> Machine<H> {
    pub fn new_array_buffer(&mut self, bytes: &[u8]) -> Eval {
        let id = self.heap.new_object(Kind::ArrayBuffer)?;
        self.heap.object_mut(id).bytes = Some(self.heap.new_buffer(bytes)?);
        Ok(Value::Object(id))
    }

    pub fn new_bytes(&mut self, bytes: &[u8]) -> Eval {
        let buffer = self.new_array_buffer(bytes)?;
        self.view(buffer)
    }

    fn view(&mut self, buffer: Value) -> Eval {
        let id = self.heap.new_object(Kind::Bytes)?;
        self.heap.object_mut(id).bytes = buffer.object().and_then(|buffer| self.heap.object(buffer).bytes);
        self.heap.push_value(id, buffer)?;
        Ok(Value::Object(id))
    }

    pub fn bytes_of(&mut self, value: Value) -> Result<Option<Vec<u8>>, Stop> {
        if let Value::Object(id) = value
            && matches!(self.heap.object(id).kind, Kind::Bytes | Kind::ArrayBuffer)
        {
            return copy(self.heap.bytes(id)).map(Some);
        }
        if !matches!(value, Value::Array(_)) {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        for value in self.values_of(value)? {
            let byte = self.as_byte(value)?;
            push(&mut bytes, byte)?;
        }
        Ok(Some(bytes))
    }

    pub fn as_byte(&mut self, value: Value) -> Result<u8, Stop> {
        self.as_number(value).map(|number| number::to_long(number) as u8)
    }

    fn zeros(value: Value) -> Result<Vec<u8>, Stop> {
        let len = value.as_number().unwrap_or(0.0).min(MAX_LENGTH) as usize;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|_| Stop::OutOfMemory)?;
        bytes.resize(len, 0);
        Ok(bytes)
    }

    pub fn make_array_buffer(&mut self, arguments: &[Value]) -> Eval {
        self.new_array_buffer(&Self::zeros(nth(arguments, 0))?)
    }

    pub fn make_bytes(&mut self, arguments: &[Value]) -> Eval {
        let source = nth(arguments, 0);
        if self.heap.kind(source) == Some(Kind::ArrayBuffer) {
            return self.view(source);
        }
        match self.bytes_of(source)? {
            Some(bytes) => self.new_bytes(&bytes),
            None => self.new_bytes(&Self::zeros(source)?),
        }
    }

    pub fn bytes_method(&mut self, id: ObjectId, name: &[u8], arguments: &[Value]) -> Eval {
        let len = self.heap.bytes(id).len();
        let (first, second) = first_two(arguments);
        Ok(match name {
            b"set" => {
                let start = self.position_from_start(second, 0, len)?;
                let bytes = self.bytes_of(first)?.unwrap_or_default();
                let count = bytes.len().min(len - start);
                self.heap.bytes_mut(id)[start..start + count].copy_from_slice(&bytes[..count]);
                Value::Undefined
            }
            b"fill" => {
                let byte = self.as_byte(first)?;
                let range = self.range(second, nth(arguments, 2), len)?;
                self.heap.bytes_mut(id)[range].fill(byte);
                Value::Object(id)
            }
            b"subarray" | b"slice" => {
                let range = self.range(first, second, len)?;
                let bytes = copy(&self.heap.bytes(id)[range])?;
                self.new_bytes(&bytes)?
            }
            b"indexOf" => {
                let byte = self.as_byte(first)?;
                self.heap.bytes(id).iter().position(|&known| known == byte).map_or((-1).into(), Value::from)
            }
            b"join" => {
                let separator = first.as_string().unwrap_or(names::COMMA);
                let text = crate::convert::decimal_list(self.heap.bytes(id), self.heap.text(separator));
                self.heap.string(&text)?.into()
            }
            b"toString" => self.as_text(Value::Object(id))?.into(),
            _ => return Ok(Value::Undefined),
        })
    }

    fn text_coder(&mut self, name: Str, native: Native) -> Eval {
        let coder = self.heap.new_object(Kind::Plain)?;
        let method = self.new_native(native)?;
        self.heap.set(coder, name, method)?;
        self.heap.set(coder, names::ENCODING, names::UTF_8.into())?;
        Ok(Value::Object(coder))
    }

    pub fn make_text_encoder(&mut self, _: &[Value]) -> Eval {
        self.text_coder(names::ENCODE, Native::EncodeText)
    }

    pub fn make_text_decoder(&mut self, _: &[Value]) -> Eval {
        self.text_coder(names::DECODE, Native::DecodeText)
    }

    pub fn encode_text(&mut self, arguments: &[Value]) -> Eval {
        let text = match nth(arguments, 0) {
            Value::Undefined => Str::EMPTY,
            text => self.as_text(text)?,
        };
        let bytes = copy(self.heap.text(text))?;
        self.new_bytes(&bytes)
    }

    pub fn decode_text(&mut self, arguments: &[Value]) -> Eval {
        let bytes = self.bytes_of(nth(arguments, 0))?.unwrap_or_default();
        self.heap.string(&bytes).map(Value::String)
    }
}
