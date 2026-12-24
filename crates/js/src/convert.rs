use alloc::vec::Vec;

use crate::heap::{Kind, ObjectId, Str};
use crate::library::date;
use crate::machine::Machine;
use crate::parser::push;
use crate::value::Value;
use crate::{Eval, Host, MAX_DEPTH, Stop, names, number};

impl<H: Host> Machine<H> {
    pub fn as_text(&mut self, value: Value) -> Result<Str, Stop> {
        if self.depth >= MAX_DEPTH {
            return Ok(names::TOO_DEEP);
        }
        self.depth += 1;
        let text = self.text_of(value);
        self.depth -= 1;
        text
    }

    fn text_of(&mut self, value: Value) -> Result<Str, Stop> {
        Ok(match value {
            Value::Undefined => names::UNDEFINED,
            Value::Null => names::NULL,
            Value::Bool(true) => names::TRUE,
            Value::Bool(false) => names::FALSE,
            Value::Number(number) => self.heap.string(&number::to_text(number))?,
            Value::String(text) => text,
            Value::Function(_) | Value::Native(_) => names::FUNCTION,
            Value::Symbol(_, description) => {
                let text = [b"Symbol(", self.heap.text(description), b")"].concat();
                self.heap.string(&text)?
            }
            Value::Array(id) => self.join_values(id, names::COMMA)?,
            Value::Object(id) => self.text_of_object(id)?,
        })
    }

    pub fn join_values(&mut self, id: ObjectId, separator: Str) -> Result<Str, Stop> {
        let mut parts = Vec::new();
        let mut at = 0;
        while let Some(&value) = self.heap.values(id).get(at) {
            if at > 0 {
                push(&mut parts, separator)?;
            }
            let part = if value.is_nullish() { Str::EMPTY } else { self.as_text(value)? };
            push(&mut parts, part)?;
            at += 1;
        }
        self.heap.join(&parts)
    }

    fn text_of_object(&mut self, id: ObjectId) -> Result<Str, Stop> {
        match self.heap.object(id).kind {
            Kind::Bound => return Ok(names::FUNCTION),
            Kind::ArrayBuffer => return Ok(names::ARRAY_BUFFER_OBJECT),
            Kind::Bytes => {
                let text = decimal_list(self.heap.bytes(id), b",");
                return self.heap.string(&text);
            }
            Kind::Date => {
                let text = date::fields(self.heap.values(id)).to_text(b' ');
                return self.heap.string(&text);
            }
            _ => {}
        }
        if let Some(text) = self.primitive_from(id, names::TO_STRING)? {
            return self.as_text(text);
        }
        self.error_text(id)
    }

    fn error_text(&mut self, id: ObjectId) -> Result<Str, Stop> {
        let own = |name| self.heap.get(id, name).and_then(Value::as_string);
        match (own(names::NAME), own(names::MESSAGE)) {
            (Some(name), Some(message)) if message.is_empty() => Ok(name),
            (Some(name), Some(message)) => self.heap.join(&[name, names::COLON, message]),
            _ => Ok(names::PLAIN_OBJECT),
        }
    }

    fn primitive_from(&mut self, id: ObjectId, method: Str) -> Result<Option<Value>, Stop> {
        let own = self.heap.get(id, method);
        let method = match own {
            Some(own) => Some(own),
            None => self.inherited(id, method, Value::Object(id))?,
        };
        let Some(method) = method.filter(|&method| self.heap.is_callable(method)) else { return Ok(None) };
        let value = self.call(method, Value::Object(id), &[])?;
        Ok(Some(value).filter(|value| !value.is_object()))
    }

    pub fn as_number(&mut self, value: Value) -> Result<f64, Stop> {
        Ok(match value {
            Value::Undefined => f64::NAN,
            Value::Number(number) => number,
            Value::Bool(value) => f64::from(u8::from(value)),
            Value::String(text) => number::parse(self.heap.text(text)),
            Value::Object(id) if self.heap.object(id).kind == Kind::Date => {
                date::fields(self.heap.values(id)).milliseconds() as f64
            }
            Value::Object(id) => {
                for method in [names::VALUE_OF, names::TO_STRING] {
                    if let Some(value) = self.primitive_from(id, method)? {
                        return self.as_number(value);
                    }
                }
                0.0
            }
            _ => 0.0,
        })
    }

    pub fn as_int(&mut self, value: Value) -> Result<i32, Stop> {
        self.as_number(value).map(number::to_int)
    }

    pub fn as_primitive(&mut self, value: Value) -> Eval {
        if !value.is_object() {
            return Ok(value);
        }
        if let Value::Object(id) = value
            && self.heap.object(id).kind != Kind::Date
            && let Some(value) = self.primitive_from(id, names::VALUE_OF)?
        {
            return Ok(value);
        }
        self.as_text(value).map(Value::String)
    }

    pub fn is_loosely_equal(&mut self, a: Value, b: Value) -> Result<bool, Stop> {
        if core::mem::discriminant(&a) == core::mem::discriminant(&b) {
            return Ok(self.heap.is_equal(a, b));
        }
        if a.is_nullish() || b.is_nullish() {
            return Ok(a.is_nullish() && b.is_nullish());
        }
        if matches!(a, Value::Symbol(..)) || matches!(b, Value::Symbol(..)) {
            return Ok(false);
        }
        match (a.object(), b.object()) {
            (Some(a), Some(b)) => Ok(a == b),
            (Some(_), None) => {
                let a = self.as_primitive(a)?;
                self.is_loosely_equal(a, b)
            }
            (None, Some(_)) => {
                let b = self.as_primitive(b)?;
                self.is_loosely_equal(a, b)
            }
            (None, None) => Ok(self.as_number(a)? == self.as_number(b)?),
        }
    }

    /// Property names of symbols start with `@@`, which keeps them out of loops and JSON.
    pub fn as_key(&mut self, value: Value) -> Result<Str, Stop> {
        let Value::Symbol(id, _) = value else { return self.as_text(value) };
        let mut key = b"@@sym:".to_vec();
        key.extend_from_slice(&number::to_text(f64::from(id)));
        self.heap.string(&key)
    }
}

pub fn decimal_list(bytes: &[u8], separator: &[u8]) -> Vec<u8> {
    let mut text = Vec::new();
    for (at, &byte) in bytes.iter().enumerate() {
        if at > 0 {
            text.extend_from_slice(separator);
        }
        text.extend_from_slice(&number::to_text(f64::from(byte)));
    }
    text
}
