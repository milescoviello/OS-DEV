use alloc::vec::Vec;

use super::heap::{Content, Path, Target, Value};
use super::tree::{Field, FieldPlace, Region, What};
use super::{DEEPEST_TERM, Error, Machine, Result};
use crate::code::*;
use crate::namespace::Kind;

const EXTERNAL: u8 = 0x15;
const VARIABLE_PACKAGE: u8 = 0x13;
const FIRST_VARIABLE: u8 = 0x60;
const LAST_VARIABLE: u8 = 0x6E;
const REFERENCE_OF: u8 = 0x71;
const INDEX: u8 = 0x88;
const CONTENT_OF: u8 = 0x83;
const NOTIFY: u8 = 0x86;
const SIZE_OF: u8 = 0x87;
const PART_OF_4: u8 = 0x8A;
const PART_OF_2: u8 = 0x8B;
const PART_OF_1: u8 = 0x8C;
const PART_OF_1_BIT: u8 = 0x8D;
const KIND_OF: u8 = 0x8E;
const PART_OF_8: u8 = 0x8F;
const CONTINUE: u8 = 0x9F;
const IF: u8 = 0xA0;
const ELSE: u8 = 0xA1;
const WHILE: u8 = 0xA2;
const NO_OPERATION: u8 = 0xA3;
const RETURN: u8 = 0xA4;
const BREAK: u8 = 0xA5;
const BREAK_POINT: u8 = 0xCC;

const MUTEX: u8 = 0x01;
const EVENT: u8 = 0x02;
const REFERENCE_IF_THERE: u8 = 0x12;
const PART_OF_BITS: u8 = 0x13;
const STALL: u8 = 0x21;
const SLEEP: u8 = 0x22;
const ACQUIRE: u8 = 0x23;
const SIGNAL: u8 = 0x24;
const WAIT: u8 = 0x25;
const RESET: u8 = 0x26;
const RELEASE: u8 = 0x27;
const REVISION: u8 = 0x30;
const DEBUG: u8 = 0x31;
const FATAL: u8 = 0x32;
const TIMER: u8 = 0x33;
const REGION: u8 = 0x80;
const FIELD: u8 = 0x81;
const DEVICE: u8 = 0x82;
const PROCESSOR: u8 = 0x83;
const POWER_RESOURCE: u8 = 0x84;
const THERMAL_ZONE: u8 = 0x85;
const FIELD_BEHIND: u8 = 0x86;
const FIELD_IN_BANK: u8 = 0x87;

pub enum Flow {
    Next,
    Break,
    Continue,
    Return(Value),
}

fn some<T>(value: Option<T>) -> Result<T> {
    value.ok_or(Error::BadCode)
}

pub fn read_path(code: &mut Code) -> Result<Path> {
    let mut path = Path::default();
    if code.peek() == Some(b'\\') {
        code.at += 1;
        path.is_from_root = true;
    }
    while code.peek() == Some(b'^') {
        code.at += 1;
        path.ups += 1;
    }
    let count = match some(code.peek())? {
        ZERO => {
            code.at += 1;
            0
        }
        TWO_NAMES => {
            code.at += 1;
            2
        }
        MANY_NAMES => {
            code.at += 1;
            some(code.next())?
        }
        _ => 1,
    };
    for _ in 0..count {
        let mut name = [0; 4];
        for byte in &mut name {
            *byte = some(code.next())?;
        }
        some(path.push(name))?;
    }
    Ok(path)
}

impl<'a> Machine<'_, 'a> {
    pub fn run(&mut self, mut code: Code<'a>) -> Result<Flow> {
        while let Some(operation) = code.peek() {
            self.step()?;
            let start = code;
            code.at += 1;
            match operation {
                RETURN => {
                    let value = self.term(&mut code)?;
                    return self.followed_out_of_the_frame(value).map(Flow::Return);
                }
                BREAK => return Ok(Flow::Break),
                CONTINUE => return Ok(Flow::Continue),
                NO_OPERATION | BREAK_POINT => {}
                ELSE => code.at = some(code.part_end())?,
                IF => match self.run_if(&mut code)? {
                    Flow::Next => {}
                    flow => return Ok(flow),
                },
                WHILE => match self.run_while(&mut code)? {
                    Flow::Next => {}
                    flow => return Ok(flow),
                },
                _ => {
                    code = start;
                    if !self.declare(&mut code)? {
                        self.term(&mut code)?;
                    }
                }
            }
        }
        Ok(Flow::Next)
    }

    /// The variables that a reference leads to end with the method.
    fn followed_out_of_the_frame(&mut self, value: Value) -> Result<Value> {
        let own = self.frames.len() - 1;
        match value {
            Value::Reference(target @ Target::Variable { frame, .. }) if frame == own => self.load(target),
            other => Ok(other),
        }
    }

    fn run_if(&mut self, code: &mut Code<'a>) -> Result<Flow> {
        let end = some(code.part_end())?;
        let mut body = code.until(end);
        let condition = self.term(&mut body)?;
        let is_true = self.integer(condition)? != 0;
        code.at = end;
        let mut otherwise = None;
        if code.peek() == Some(ELSE) {
            code.at += 1;
            let end = some(code.part_end())?;
            otherwise = Some(code.until(end));
            code.at = end;
        }
        let chosen = if is_true { Some(body) } else { otherwise };
        chosen.map_or(Ok(Flow::Next), |body| self.run(body))
    }

    fn run_while(&mut self, code: &mut Code<'a>) -> Result<Flow> {
        let end = some(code.part_end())?;
        let whole = code.until(end);
        code.at = end;
        loop {
            self.step()?;
            let mut body = whole;
            let condition = self.term(&mut body)?;
            if self.integer(condition)? == 0 {
                return Ok(Flow::Next);
            }
            match self.run(body)? {
                Flow::Next | Flow::Continue => {}
                Flow::Break => return Ok(Flow::Next),
                flow @ Flow::Return(_) => return Ok(flow),
            }
        }
    }

    fn define(&mut self, path: &Path, what: What<'a>) -> Result<usize> {
        let node = self.tree.define(self.scope(), path, what)?;
        let frame = self.frame()?;
        frame.created.try_reserve(1).map_err(|_| Error::NoMemory)?;
        frame.created.push(node);
        Ok(node)
    }

    /// A mistake in one part does not take away what comes after it.
    fn run_inside(&mut self, scope: usize, body: Code<'a>) -> Result<()> {
        let before = core::mem::replace(&mut self.frame()?.scope, scope);
        let result = self.run(body);
        self.frame()?.scope = before;
        if let Err(error) = result {
            self.first_error.get_or_insert(error);
        }
        Ok(())
    }

    fn declare_place(&mut self, code: &mut Code<'a>, kind: Kind, skipped: usize) -> Result<()> {
        let end = some(code.part_end())?;
        let path = read_path(code)?;
        code.at += skipped;
        let body = code.until(end);
        code.at = end;
        let node = self.define(&path, What::Place(kind))?;
        self.run_inside(node, body)
    }

    fn declare(&mut self, code: &mut Code<'a>) -> Result<bool> {
        let start = *code;
        match some(code.next())? {
            NAME => {
                let path = read_path(code)?;
                let value = self.term(code)?;
                self.define(&path, What::Value(value))?;
            }
            SCOPE => {
                let end = some(code.part_end())?;
                let path = read_path(code)?;
                let body = code.until(end);
                code.at = end;
                if let Some(node) = self.tree.find(self.scope(), &path) {
                    self.run_inside(node, body)?;
                }
            }
            METHOD => {
                let end = some(code.part_end())?;
                let path = read_path(code)?;
                let arguments = usize::from(some(code.next())? & 7);
                self.define(&path, What::Method { code: code.until(end), arguments })?;
                code.at = end;
            }
            ALIAS => {
                let (known, new) = (read_path(code)?, read_path(code)?);
                if let Some(node) = self.tree.find(self.scope(), &known) {
                    self.define(&new, What::Alias(node))?;
                }
            }
            EXTERNAL => {
                read_path(code)?;
                code.at += 2;
            }
            operation @ (PART_OF_1 | PART_OF_2 | PART_OF_4 | PART_OF_8 | PART_OF_1_BIT) => {
                let (unit, bits) = match operation {
                    PART_OF_1_BIT => (1, 1),
                    PART_OF_1 => (8, 8),
                    PART_OF_2 => (8, 16),
                    PART_OF_4 => (8, 32),
                    _ => (8, 64),
                };
                self.declare_part_of_buffer(code, unit, Some(bits))?;
            }
            EXTENDED => {
                if !self.declare_extended(code)? {
                    *code = start;
                    return Ok(false);
                }
            }
            _ => {
                *code = start;
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn declare_extended(&mut self, code: &mut Code<'a>) -> Result<bool> {
        match some(code.next())? {
            DEVICE => self.declare_place(code, Kind::Device, 0)?,
            THERMAL_ZONE => self.declare_place(code, Kind::ThermalZone, 0)?,
            PROCESSOR => self.declare_place(code, Kind::Processor, 6)?,
            POWER_RESOURCE => self.declare_place(code, Kind::PowerResource, 3)?,
            MUTEX => {
                let path = read_path(code)?;
                code.at += 1;
                self.define(&path, What::Place(Kind::Mutex))?;
            }
            EVENT => {
                let path = read_path(code)?;
                self.define(&path, What::Place(Kind::Event))?;
            }
            REGION => {
                let path = read_path(code)?;
                let space = some(code.next())?;
                let (start, len) = (self.integer_term(code)?, self.integer_term(code)?);
                self.define(&path, What::Region(Region { space, start, len }))?;
            }
            PART_OF_BITS => self.declare_part_of_buffer(code, 1, None)?,
            kind @ (FIELD | FIELD_BEHIND | FIELD_IN_BANK) => self.declare_fields(code, kind)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn declare_part_of_buffer(&mut self, code: &mut Code<'a>, unit: usize, bits: Option<usize>) -> Result<()> {
        let whole = self.term(code)?;
        let Value::Buffer(buffer) = self.followed(whole)? else { return Err(Error::NotAValue) };
        let at = self.integer_term(code)? as usize;
        let bits = if let Some(bits) = bits { bits } else { self.integer_term(code)? as usize };
        let path = read_path(code)?;
        let end = at.checked_mul(unit).and_then(|at| at.checked_add(bits)).ok_or(Error::OutOfRegion)?;
        if bits == 0 || end > self.heap.bytes(buffer).len() * 8 {
            return Err(Error::OutOfRegion);
        }
        self.define(&path, What::PartOfBuffer { buffer, at: at * unit, bits }).map(|_| ())
    }

    fn known(&self, path: &Path) -> Result<usize> {
        let name = path.names().last().copied().unwrap_or_default();
        self.tree.find(self.scope(), path).ok_or(Error::NoObject(name))
    }

    fn declare_fields(&mut self, code: &mut Code<'a>, kind: u8) -> Result<()> {
        const SKIPS: u8 = 0x00;
        const CHANGES_ACCESS: u8 = 0x01;
        const CONNECTION: u8 = 0x02;
        const CHANGES_ACCESS_FURTHER: u8 = 0x03;
        let end = some(code.part_end())?;
        let mut list = code.until(end);
        code.at = end;
        let first = read_path(&mut list)?;
        let first = self.known(&first)?;
        let place = match kind {
            FIELD => FieldPlace::Region(first),
            FIELD_BEHIND => {
                let data = read_path(&mut list)?;
                FieldPlace::Behind { index: first, data: self.known(&data)? }
            }
            _ => {
                let bank = read_path(&mut list)?;
                let bank = self.known(&bank)?;
                FieldPlace::InBank { region: first, bank, value: self.integer_term(&mut list)? }
            }
        };
        let mut flags = some(list.next())?;
        let mut at = 0usize;
        while let Some(next) = list.peek() {
            let len = |list: &mut Code| {
                let start = list.at;
                list.part_end().map(|end| end - start)
            };
            match next {
                SKIPS => {
                    list.at += 1;
                    at = some(len(&mut list).and_then(|bits| at.checked_add(bits)))?;
                }
                CHANGES_ACCESS | CHANGES_ACCESS_FURTHER => {
                    flags = flags & !15 | some(list.bytes.get(list.at + 1).copied())? & 15;
                    list.at += if next == CHANGES_ACCESS { 3 } else { 4 };
                }
                CONNECTION => {
                    list.at += 1;
                    if starts_name(some(list.peek())?) {
                        read_path(&mut list).map(|_| ())?
                    } else {
                        some(list.skip_data())?
                    }
                }
                _ => {
                    let mut name = [0; 4];
                    for byte in &mut name {
                        *byte = some(list.next())?;
                    }
                    let bits = some(len(&mut list))?;
                    let mut path = Path::default();
                    some(path.push(name))?;
                    if bits != 0 {
                        self.define(&path, What::Field(Field { place, at, bits, flags }))?;
                    }
                    at = some(at.checked_add(bits))?;
                }
            }
        }
        Ok(())
    }

    pub fn integer_term(&mut self, code: &mut Code<'a>) -> Result<u64> {
        let value = self.term(code)?;
        self.integer(value)
    }

    pub fn term(&mut self, code: &mut Code<'a>) -> Result<Value> {
        self.step()?;
        if self.terms == DEEPEST_TERM * 4 {
            return Err(Error::TooDeep);
        }
        self.terms += 1;
        let value = self.term_inside(code);
        self.terms -= 1;
        value
    }

    fn term_inside(&mut self, code: &mut Code<'a>) -> Result<Value> {
        let operation = some(code.peek())?;
        if starts_name(operation) {
            return self.name_term(code);
        }
        code.at += 1;
        let number = |value: Option<u64>| some(value).map(Value::Integer);
        match operation {
            ZERO => Ok(Value::Integer(0)),
            ONE => Ok(Value::Integer(1)),
            ONES => Ok(Value::Integer(self.cut(u64::MAX))),
            BYTE => number(code.number(1)),
            WORD => number(code.number(2)),
            DOUBLE_WORD => number(code.number(4)),
            QUAD_WORD => number(code.number(8)),
            STRING => self.text(code),
            BUFFER => self.buffer(code),
            PACKAGE | VARIABLE_PACKAGE => self.package(code, operation == VARIABLE_PACKAGE),
            FIRST_VARIABLE..=LAST_VARIABLE => Ok(self.frame()?.variables[usize::from(operation - FIRST_VARIABLE)]),
            EXTENDED => self.extended_term(code),
            REFERENCE_OF => Ok(self.target(code)?.map_or(Value::None, Value::Reference)),
            CONTENT_OF => {
                let value = self.term(code)?;
                self.content_of(value)
            }
            INDEX => self.index(code),
            NOTIFY => self.notify(code),
            SIZE_OF => {
                let value = self.term(code)?;
                let len = match self.followed(value)? {
                    Value::Buffer(id) | Value::Text(id) | Value::Package(id) => self.heap.len(id),
                    _ => return Err(Error::NotAValue),
                };
                Ok(Value::Integer(len as u64))
            }
            KIND_OF => self.kind_of(code),
            _ => self.operate(operation, code),
        }
    }

    fn text(&mut self, code: &mut Code<'a>) -> Result<Value> {
        let rest = some(code.bytes[..code.end].get(code.at..))?;
        let len = some(rest.iter().position(|&byte| byte == 0))?;
        code.at += len + 1;
        Ok(Value::Text(self.heap.bytes_of(&rest[..len])?))
    }

    fn buffer(&mut self, code: &mut Code<'a>) -> Result<Value> {
        const LARGEST: u64 = 1 << 20;
        let end = some(code.part_end())?;
        let mut body = code.until(end);
        code.at = end;
        let len = self.integer_term(&mut body)?;
        let given = some(body.bytes[..body.end].get(body.at..))?;
        if len > LARGEST {
            return Err(Error::NoMemory);
        }
        let len = (len as usize).max(given.len());
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|_| Error::NoMemory)?;
        bytes.extend_from_slice(given);
        bytes.resize(len, 0);
        Ok(Value::Buffer(self.heap.add(Content::Bytes(bytes))?))
    }

    fn package(&mut self, code: &mut Code<'a>, has_term: bool) -> Result<Value> {
        const LARGEST: usize = 1 << 12;
        let end = some(code.part_end())?;
        let mut body = code.until(end);
        code.at = end;
        let count = if has_term { self.integer_term(&mut body)? as usize } else { some(body.next())?.into() };
        if count > LARGEST {
            return Err(Error::NoMemory);
        }
        let mut values = Vec::new();
        values.try_reserve_exact(count).map_err(|_| Error::NoMemory)?;
        while let Some(next) = body.peek().filter(|_| values.len() < count) {
            values.push(if starts_name(next) {
                let path = read_path(&mut body)?;
                Value::Name(self.heap.add(Content::Path { scope: self.scope(), path })?)
            } else {
                self.term(&mut body)?
            });
        }
        values.resize(count, Value::None);
        Ok(Value::Package(self.heap.add(Content::Values(values))?))
    }

    fn name_term(&mut self, code: &mut Code<'a>) -> Result<Value> {
        let path = read_path(code)?;
        let node = self.known(&path)?;
        let count = match self.tree.node(node).what {
            What::Method { arguments, .. } => arguments,
            What::KnowsSystem => {
                let asked = self.term(code)?;
                let asked = self.bytes_of(asked)?;
                return Ok(Value::Integer(if is_known_system(&asked) { self.cut(u64::MAX) } else { 0 }));
            }
            _ => return self.load_node(node),
        };
        let mut arguments = [Value::None; 7];
        for argument in &mut arguments[..count] {
            *argument = self.term(code)?;
        }
        self.call(node, &arguments[..count])
    }

    pub fn target(&mut self, code: &mut Code<'a>) -> Result<Option<Target>> {
        let next = some(code.peek())?;
        if starts_name(next) {
            let path = read_path(code)?;
            return self.known(&path).map(|node| Some(Target::Node(node)));
        }
        code.at += 1;
        match next {
            ZERO => Ok(None),
            FIRST_VARIABLE..=LAST_VARIABLE => {
                let frame = self.frames.len() - 1;
                Ok(Some(Target::Variable { frame, slot: (next - FIRST_VARIABLE).into() }))
            }
            EXTENDED if code.peek() == Some(DEBUG) => {
                code.at += 1;
                Ok(None)
            }
            INDEX | REFERENCE_OF | CONTENT_OF => {
                code.at -= usize::from(next != CONTENT_OF);
                match self.term(code)? {
                    Value::Reference(target) => Ok(Some(target)),
                    _ => Err(Error::NotAValue),
                }
            }
            _ => Err(Error::Operation(next, 0)),
        }
    }

    pub fn store_to(&mut self, target: Option<Target>, value: Value) -> Result<()> {
        target.map_or(Ok(()), |target| self.store(target, value))
    }

    fn content_of(&mut self, value: Value) -> Result<Value> {
        match value {
            Value::Reference(target) => self.load(target),
            Value::Text(id) => {
                let path = str::from_utf8(self.heap.bytes(id)).ok().and_then(Path::parse).ok_or(Error::NotAValue)?;
                let node = self.known(&path)?;
                self.load_node(node)
            }
            other => Ok(other),
        }
    }

    fn index(&mut self, code: &mut Code<'a>) -> Result<Value> {
        let whole = self.term(code)?;
        let whole = self.followed(whole)?;
        let index = self.integer_term(code)? as usize;
        let (Value::Buffer(id) | Value::Text(id) | Value::Package(id)) = whole else { return Err(Error::NotAValue) };
        if index >= self.heap.len(id) {
            return Err(Error::OutOfRegion);
        }
        let reference = Value::Reference(Target::Element(id, index));
        let target = self.target(code)?;
        self.store_to(target, reference)?;
        Ok(reference)
    }

    fn notify(&mut self, code: &mut Code<'a>) -> Result<Value> {
        let target = self.target(code)?;
        let value = self.integer_term(code)?;
        let node = match target {
            Some(Target::Node(node)) => Some(node),
            Some(target) => match self.load(target)? {
                Value::Node(node) => Some(node),
                _ => None,
            },
            None => None,
        };
        if let Some(node) = node {
            let path = self.tree.path_of(node);
            self.host.notify(&path, value);
        }
        Ok(Value::Integer(0))
    }

    fn kind_of(&mut self, code: &mut Code<'a>) -> Result<Value> {
        let Some(target) = self.target(code)? else { return Ok(Value::Integer(16)) };
        let of_node = |what: &What| match what {
            What::Field(_) => Some(5),
            What::Place(Kind::Device) => Some(6),
            What::Place(Kind::Event) => Some(7),
            What::Method { .. } | What::KnowsSystem => Some(8),
            What::Place(Kind::Mutex) => Some(9),
            What::Region(_) => Some(10),
            What::Place(Kind::PowerResource) => Some(11),
            What::Place(Kind::Processor) => Some(12),
            What::Place(Kind::ThermalZone) => Some(13),
            What::PartOfBuffer { .. } => Some(14),
            What::Place(_) => Some(0),
            What::Value(_) | What::Alias(_) => None,
        };
        if let Target::Node(node) = target
            && let Some(kind) = of_node(&self.tree.node(node).what)
        {
            return Ok(Value::Integer(kind));
        }
        let value = self.load(target)?;
        Ok(Value::Integer(match self.followed(value)? {
            Value::Integer(_) => 1,
            Value::Text(_) => 2,
            Value::Buffer(_) => 3,
            Value::Package(_) => 4,
            Value::Node(node) => of_node(&self.tree.node(node).what).unwrap_or(0),
            _ => 0,
        }))
    }

    fn extended_term(&mut self, code: &mut Code<'a>) -> Result<Value> {
        const US_PER_MS: u64 = 1000;
        const LONGEST_MS: u64 = 10_000;
        let operation = some(code.next())?;
        match operation {
            REFERENCE_IF_THERE => {
                let found = if starts_name(some(code.peek())?) {
                    let path = read_path(code)?;
                    self.tree.find(self.scope(), &path).map(Target::Node)
                } else {
                    self.target(code)?
                };
                let target = self.target(code)?;
                let Some(found) = found else { return Ok(Value::Integer(0)) };
                self.store_to(target, Value::Reference(found))?;
                return Ok(Value::Integer(self.cut(u64::MAX)));
            }
            STALL => {
                let us = self.integer_term(code)?;
                self.host.wait_us(us.min(US_PER_MS));
            }
            SLEEP => {
                let ms = self.integer_term(code)?;
                self.host.wait_us(ms.min(LONGEST_MS) * US_PER_MS);
            }
            // Only one method runs at a time, so every lock is free.
            ACQUIRE => {
                self.target(code)?;
                code.at += 2;
            }
            RELEASE | SIGNAL | RESET => _ = self.target(code)?,
            WAIT => {
                self.target(code)?;
                self.term(code)?;
            }
            REVISION => return Ok(Value::Integer(2)),
            DEBUG => {}
            FATAL => return Err(Error::Fatal),
            TIMER => return Ok(Value::Integer(self.host.now_in_100_ns())),
            _ => return self.operate_extended(operation, code),
        }
        Ok(Value::Integer(0))
    }
}

/// Firmware asks for the name of the system, and some of it turns features off for one that it does not know.
fn is_known_system(asked: &[u8]) -> bool {
    const YEARS: [&[u8]; 9] = [b"2000", b"2001", b"2001.1", b"2006", b"2006.1", b"2009", b"2012", b"2013", b"2015"];
    let year = asked.strip_prefix(b"Windows ");
    year.is_some_and(|year| YEARS.contains(&year) || year.starts_with(b"2001 SP") || year.starts_with(b"2006 SP"))
}
