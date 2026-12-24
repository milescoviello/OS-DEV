use alloc::vec::Vec;

use crate::heap::{Kind, ObjectId, Str, copy};
use crate::library::{first_two, nth};
use crate::machine::Machine;
use crate::value::Value;
use crate::{Eval, Host, MAX_DEPTH, Stop, names, number};

const INVALID: Stop = Stop::Failed("JSON.parse: invalid JSON");
const MAX_INDENT: usize = 15;

struct Writer {
    text: Vec<u8>,
    limit: usize,
    indent: Str,
    allowed: Option<ObjectId>,
    replacer: Option<Value>,
}

impl Writer {
    fn put(&mut self, text: &[u8]) -> Result<(), Stop> {
        if self.text.len() + text.len() > self.limit {
            return Err(Stop::OutOfMemory);
        }
        self.text.try_reserve(text.len()).map_err(|_| Stop::OutOfMemory)?;
        self.text.extend_from_slice(text);
        Ok(())
    }

    fn put_string(&mut self, text: &[u8]) -> Result<(), Stop> {
        self.put(b"\"")?;
        for &byte in text {
            match byte {
                b'"' | b'\\' => self.put(&[b'\\', byte])?,
                b'\n' => self.put(b"\\n")?,
                b'\t' => self.put(b"\\t")?,
                b'\r' => self.put(b"\\r")?,
                0x08 => self.put(b"\\b")?,
                0x0c => self.put(b"\\f")?,
                0..0x20 => {
                    let digit = |value: u8| b"0123456789abcdef"[usize::from(value)];
                    self.put(&[b'\\', b'u', b'0', b'0', digit(byte >> 4), digit(byte & 15)])?;
                }
                _ => self.put(&[byte])?,
            }
        }
        self.put(b"\"")
    }
}

fn is_skipped(value: Value) -> bool {
    matches!(value, Value::Undefined | Value::Function(_) | Value::Native(_) | Value::Symbol(..))
}

impl<H: Host> Machine<H> {
    fn new_line(&self, writer: &mut Writer, depth: usize) -> Result<(), Stop> {
        if writer.indent.is_empty() {
            return Ok(());
        }
        writer.put(b"\n")?;
        for _ in 0..depth {
            writer.put(self.heap.text(writer.indent))?;
        }
        Ok(())
    }

    fn replaced(&mut self, writer: &Writer, key: Str, value: Value) -> Eval {
        match writer.replacer {
            Some(replacer) => self.call(replacer, Value::Undefined, &[key.into(), value]),
            None => Ok(value),
        }
    }

    fn write_json(&mut self, writer: &mut Writer, value: Value, depth: usize) -> Result<(), Stop> {
        if self.depth >= MAX_DEPTH {
            return writer.put(b"null");
        }
        self.depth += 1;
        let result = self.write_value(writer, value, depth);
        self.depth -= 1;
        result
    }

    fn write_value(&mut self, writer: &mut Writer, value: Value, depth: usize) -> Result<(), Stop> {
        match self.without_proxies(value) {
            Value::Bool(value) => writer.put(if value { b"true" } else { b"false" }),
            Value::Number(number) if number.is_finite() => writer.put(&number::to_text(number)),
            Value::String(text) => writer.put_string(self.heap.text(text)),
            Value::Array(id) => self.write_array(writer, id, depth),
            Value::Object(id) => self.write_object(writer, id, depth),
            _ => writer.put(b"null"),
        }
    }

    fn write_array(&mut self, writer: &mut Writer, id: ObjectId, depth: usize) -> Result<(), Stop> {
        writer.put(b"[")?;
        let mut at = 0;
        while let Some(&value) = self.heap.values(id).get(at) {
            if at > 0 {
                writer.put(b",")?;
            }
            self.new_line(writer, depth + 1)?;
            let value = if writer.replacer.is_some() {
                let key = self.heap.string(&number::to_text(at as f64))?;
                self.replaced(writer, key, value)?
            } else {
                value
            };
            self.write_json(writer, value, depth + 1)?;
            at += 1;
        }
        if at > 0 {
            self.new_line(writer, depth)?;
        }
        writer.put(b"]")
    }

    fn write_object(&mut self, writer: &mut Writer, id: ObjectId, depth: usize) -> Result<(), Stop> {
        let object = Value::Object(id);
        if self.heap.object(id).kind == Kind::Date {
            let text = self.as_text(object)?;
            return writer.put_string(self.heap.text(text));
        }
        if let Some(convert) = self.heap.get(id, names::TO_JSON).filter(|&convert| self.heap.is_callable(convert)) {
            let value = self.call(convert, object, &[])?;
            return self.write_json(writer, value, depth);
        }
        writer.put(b"{")?;
        let mut is_first = true;
        let mut keys = self.keys(object);
        while let Some(Value::String(key)) = self.next(&mut keys)? {
            let is_allowed = writer.allowed.is_none_or(|allowed| {
                let is_key =
                    |&allowed: &Value| allowed.as_string().is_some_and(|allowed| self.heap.is_same(allowed, key));
                self.heap.values(allowed).iter().any(is_key)
            });
            if !is_allowed {
                continue;
            }
            let value = self.heap.get(id, key).unwrap_or(Value::Undefined);
            let value = self.read(value, object)?;
            let value = self.replaced(writer, key, value)?;
            if is_skipped(value) {
                continue;
            }
            if !is_first {
                writer.put(b",")?;
            }
            is_first = false;
            self.new_line(writer, depth + 1)?;
            writer.put_string(self.heap.text(key))?;
            writer.put(if writer.indent.is_empty() { b":" } else { b": " })?;
            self.write_json(writer, value, depth + 1)?;
        }
        if !is_first {
            self.new_line(writer, depth)?;
        }
        writer.put(b"}")
    }

    pub fn json_stringify(&mut self, arguments: &[Value]) -> Eval {
        let (value, filter) = first_two(arguments);
        let indent = match nth(arguments, 2) {
            Value::Number(count) => self.heap.cycle_text(names::SPACE, number::to_int(count).clamp(0, 10) as usize)?,
            Value::String(text) => text.slice(0, text.len().min(MAX_INDENT)),
            _ => Str::EMPTY,
        };
        let mut writer = Writer {
            text: Vec::new(),
            limit: self.heap.limit(),
            indent,
            allowed: if let Value::Array(id) = filter { Some(id) } else { None },
            replacer: Some(filter).filter(|&filter| self.heap.is_callable(filter)),
        };
        let value = self.replaced(&writer, Str::EMPTY, value)?;
        if is_skipped(value) {
            return Ok(Value::Undefined);
        }
        self.write_json(&mut writer, value, 0)?;
        self.heap.string(&writer.text).map(Value::String)
    }

    pub fn json_parse(&mut self, arguments: &[Value]) -> Eval {
        let (text, reviver) = first_two(arguments);
        let Value::String(text) = text else { return Ok(Value::Undefined) };
        let mut reader = Reader { text: copy(self.heap.text(text))?, at: 0 };
        let value = self.read_json(&mut reader)?;
        reader.skip_spaces();
        if reader.at != reader.text.len() {
            return Err(INVALID);
        }
        if !self.heap.is_callable(reviver) {
            return Ok(value);
        }
        let root = self.heap.new_object(Kind::Plain)?;
        self.heap.set(root, Str::EMPTY, value)?;
        self.revive(value, Value::Object(root), Str::EMPTY, reviver)
    }

    fn revive(&mut self, value: Value, holder: Value, key: Str, reviver: Value) -> Eval {
        self.nested("max call depth", |engine| {
            if let Value::Object(id) = value {
                let mut at = 0;
                while let Some(&key) = engine.heap.object(id).keys.get(at) {
                    let revived = engine.revive(nth(engine.heap.values(id), at), value, key, reviver)?;
                    if matches!(revived, Value::Undefined) {
                        engine.heap.delete(id, key);
                    } else {
                        engine.heap.set(id, key, revived)?;
                        at += 1;
                    }
                }
            } else if let Value::Array(id) = value {
                for at in 0..engine.heap.values(id).len() {
                    let key = engine.heap.string(&number::to_text(at as f64))?;
                    let revived = engine.revive(nth(engine.heap.values(id), at), value, key, reviver)?;
                    if let Some(place) = engine.heap.object_mut(id).values.get_mut(at) {
                        *place = revived;
                    }
                }
            }
            engine.call(reviver, holder, &[key.into(), value])
        })
    }

    fn read_json(&mut self, reader: &mut Reader) -> Eval {
        if self.depth >= MAX_DEPTH {
            return Err(INVALID);
        }
        self.depth += 1;
        let value = self.read_value(reader);
        self.depth -= 1;
        value
    }

    fn read_value(&mut self, reader: &mut Reader) -> Eval {
        reader.skip_spaces();
        match reader.peek() {
            Some(b'{') => self.read_object(reader),
            Some(b'[') => {
                reader.at += 1;
                let array = self.heap.new_array(&[])?;
                reader.skip_spaces();
                if reader.take(b"]") {
                    return Ok(array);
                }
                loop {
                    let value = self.read_json(reader)?;
                    self.push_onto(array, value)?;
                    if reader.ends(b"]")? {
                        return Ok(array);
                    }
                }
            }
            Some(b'"') => self.heap.string(&reader.string()?).map(Value::String),
            Some(b'-' | b'0'..=b'9') => reader.number().map(Value::Number),
            _ if reader.take(b"true") => Ok(true.into()),
            _ if reader.take(b"false") => Ok(false.into()),
            _ if reader.take(b"null") => Ok(Value::Null),
            _ => Err(INVALID),
        }
    }

    fn read_object(&mut self, reader: &mut Reader) -> Eval {
        reader.at += 1;
        let object = self.heap.new_object(Kind::Plain)?;
        reader.skip_spaces();
        if reader.take(b"}") {
            return Ok(Value::Object(object));
        }
        loop {
            reader.skip_spaces();
            if reader.peek() != Some(b'"') {
                return Err(INVALID);
            }
            let key = self.heap.string(&reader.string()?)?;
            reader.skip_spaces();
            if !reader.take(b":") {
                return Err(INVALID);
            }
            let value = self.read_json(reader)?;
            self.heap.set(object, key, value)?;
            if reader.ends(b"}")? {
                return Ok(Value::Object(object));
            }
        }
    }
}

struct Reader {
    text: Vec<u8>,
    at: usize,
}

impl Reader {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn take(&mut self, word: &[u8]) -> bool {
        let found = self.text[self.at..].starts_with(word);
        if found {
            self.at += word.len();
        }
        found
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn ends(&mut self, close: &[u8]) -> Result<bool, Stop> {
        self.skip_spaces();
        if self.take(b",") {
            return Ok(false);
        }
        if self.take(close) { Ok(true) } else { Err(INVALID) }
    }

    fn digits(&mut self) -> Result<(), Stop> {
        let start = self.at;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.at += 1;
        }
        if self.at > start { Ok(()) } else { Err(INVALID) }
    }

    fn number(&mut self) -> Result<f64, Stop> {
        let start = self.at;
        self.take(b"-");
        if !self.take(b"0") {
            self.digits()?;
        }
        if self.take(b".") {
            self.digits()?;
        }
        if self.take(b"e") || self.take(b"E") {
            if !self.take(b"+") {
                self.take(b"-");
            }
            self.digits()?;
        }
        Ok(number::parse(&self.text[start..self.at]))
    }

    fn string(&mut self) -> Result<Vec<u8>, Stop> {
        let start = self.at + 1;
        let mut end = start;
        while *self.text.get(end).ok_or(INVALID)? != b'"' {
            end += if self.text[end] == b'\\' { 2 } else { 1 };
        }
        self.at = end + 1;
        let raw = &self.text[start..end];
        let mut text = Vec::new();
        text.try_reserve_exact(raw.len()).map_err(|_| Stop::OutOfMemory)?;
        let mut at = 0;
        while let Some(&byte) = raw.get(at) {
            at += 1;
            if byte != b'\\' {
                text.push(byte);
                continue;
            }
            let escape = *raw.get(at).ok_or(INVALID)?;
            at += 1;
            text.push(match escape {
                b'u' => {
                    at += 4;
                    let digits = raw.get(at - 4..at).ok_or(INVALID)?;
                    let code =
                        digits.iter().try_fold(0, |code, &byte| Some(code * 16 + u32::from(number::digit(byte, 16)?)));
                    code.ok_or(INVALID)? as u8
                }
                b'n' => b'\n',
                b't' => b'\t',
                b'r' => b'\r',
                b'b' => 0x08,
                b'f' => 0x0c,
                b'"' | b'\\' | b'/' => escape,
                _ => return Err(INVALID),
            });
        }
        Ok(text)
    }
}
