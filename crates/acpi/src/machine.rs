mod fields;
mod heap;
mod operations;
mod terms;
mod tree;

use alloc::string::String;
use alloc::vec::Vec;

pub use heap::Path;
use heap::{Content, Heap, Target, Value};
use tree::{ROOT, Tree, What};

use crate::code::Code;
use crate::namespace::{Kind, Name};
use crate::tables::HEADER;
use fields::{get_bits, set_bits};

const MOST_STEPS: u32 = 2_000_000;
const DEEPEST_CALL: usize = 24;
const DEEPEST_TERM: usize = 48;
const DEEPEST_PACKAGE: usize = 8;
const VARIABLES: usize = 15;
const FIRST_ARGUMENT: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    NoObject(Name),
    NoDevice,
    NotAField,
    NotAValue,
    OutOfRegion,
    Hardware,
    Space(u8),
    Operation(u8, u8),
    BadCode,
    TooDeep,
    TooLong,
    NoMemory,
    DividedByZero,
    Fatal,
}

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    Memory,
    Ports,
    Pci { bus: u8, slot: u8, function: u8 },
    Controller,
}

pub trait Host {
    fn read(&mut self, space: Space, address: u64, bytes: usize) -> Option<u64>;
    fn write(&mut self, space: Space, address: u64, bytes: usize, value: u64) -> Option<()>;
    fn wait_us(&mut self, us: u64);
    fn now_in_100_ns(&mut self) -> u64;
    fn notify(&mut self, path: &str, value: u64);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    None,
    Integer(u64),
    Text(String),
    Buffer(Vec<u8>),
    Package(Vec<Self>),
    Path(String),
}

impl Data {
    pub const fn integer(&self) -> Option<u64> {
        if let Self::Integer(value) = self { Some(*value) } else { None }
    }

    pub fn parts(&self) -> &[Self] {
        if let Self::Package(parts) = self { parts } else { &[] }
    }
}

struct Frame {
    variables: [Value; VARIABLES],
    scope: usize,
    created: Vec<usize>,
}

pub struct State<'a> {
    tree: Tree<'a>,
    heap: Heap,
    has_long_integers: bool,
}

struct Machine<'s, 'a> {
    tree: &'s mut Tree<'a>,
    heap: &'s mut Heap,
    has_long_integers: bool,
    host: &'s mut dyn Host,
    frames: Vec<Frame>,
    terms: usize,
    steps: u32,
    first_error: Option<Error>,
}

impl<'a> State<'a> {
    pub fn new() -> Self {
        let mut state = Self { tree: Tree::new(), heap: Heap::default(), has_long_integers: true };
        let system = state.heap.bytes_of(b"Microsoft Windows NT").map_or(Value::None, Value::Text);
        for (name, what) in [
            (*b"_OSI", What::KnowsSystem),
            (*b"_OS_", What::Value(system)),
            (*b"_REV", What::Value(Value::Integer(2))),
            (*b"_GL_", What::Place(Kind::Mutex)),
        ] {
            _ = state.tree.add(ROOT, name, what);
        }
        state
    }

    fn machine<'s>(&'s mut self, host: &'s mut dyn Host) -> Machine<'s, 'a> {
        Machine {
            tree: &mut self.tree,
            heap: &mut self.heap,
            has_long_integers: self.has_long_integers,
            host,
            frames: Vec::new(),
            terms: 0,
            steps: 0,
            first_error: None,
        }
    }

    /// The first table decides how long an integer is: the old ones count with 32 bits.
    pub fn load(&mut self, table: &'a [u8], host: &mut dyn Host) -> Result<()> {
        const REVISION: usize = 8;
        if table.starts_with(b"DSDT") {
            self.has_long_integers = table.get(REVISION).is_some_and(|&revision| revision >= 2);
        }
        let code = Code::new(table, HEADER.min(table.len()), table.len());
        self.run(code, host)
    }

    pub fn run(&mut self, code: Code<'a>, host: &mut dyn Host) -> Result<()> {
        let mut machine = self.machine(host);
        machine.enter(ROOT, &[])?;
        let result = machine.run(code).map(|_| ());
        let first_error = machine.first_error;
        self.clean();
        result.and(first_error.map_or(Ok(()), Err))
    }

    pub fn add_method(&mut self, name: Name, arguments: usize, code: &'a [u8]) -> Result<()> {
        let what = What::Method { code: Code::new(code, 0, code.len()), arguments };
        self.tree.add(ROOT, name, what).map(|_| ())
    }

    fn clean(&mut self) {
        self.heap.keep_only(self.tree.values());
    }

    pub fn has(&self, path: &str) -> bool {
        Path::parse(path).is_some_and(|path| self.tree.find(ROOT, &path).is_some())
    }

    pub fn call(&mut self, path: &str, arguments: &[Data], host: &mut dyn Host) -> Result<Data> {
        let node = Path::parse(path).and_then(|path| self.tree.find(ROOT, &path)).ok_or(Error::NoObject(*b"____"))?;
        let mut machine = self.machine(host);
        let mut values = [Value::None; 7];
        for (place, argument) in values.iter_mut().zip(arguments) {
            *place = machine.value_of(argument)?;
        }
        let result = machine.call(node, &values[..arguments.len().min(7)]);
        let data = result.and_then(|value| machine.data_of(value, DEEPEST_PACKAGE));
        self.clean();
        data
    }

    pub fn devices(&self) -> Vec<String> {
        self.tree.of_kind(Kind::Device).map(|node| self.tree.path_of(node)).collect()
    }

    pub fn places(&self, kind: Kind) -> Vec<String> {
        self.tree.of_kind(kind).map(|node| self.tree.path_of(node)).collect()
    }

    pub fn names_in(&self, path: &str) -> Vec<Name> {
        let node = Path::parse(path).and_then(|path| self.tree.find(ROOT, &path));
        node.map_or(Vec::new(), |node| self.tree.children(node).map(|child| self.tree.node(child).name).collect())
    }
}

impl Default for State<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> Machine<'_, 'a> {
    fn enter(&mut self, scope: usize, arguments: &[Value]) -> Result<()> {
        if self.frames.len() >= DEEPEST_CALL {
            return Err(Error::TooDeep);
        }
        let mut variables = [Value::None; VARIABLES];
        variables[FIRST_ARGUMENT..].iter_mut().zip(arguments).for_each(|(place, &value)| *place = value);
        self.frames.try_reserve(1).map_err(|_| Error::NoMemory)?;
        self.frames.push(Frame { variables, scope, created: Vec::new() });
        Ok(())
    }

    fn call(&mut self, node: usize, arguments: &[Value]) -> Result<Value> {
        let What::Method { code, .. } = self.tree.node(node).what else { return self.load_node(node) };
        self.enter(node, arguments)?;
        let result = self.run(code);
        if let Some(frame) = self.frames.pop() {
            frame.created.into_iter().rev().for_each(|node| self.tree.remove(node));
        }
        Ok(match result? {
            terms::Flow::Return(value) => value,
            _ => Value::Integer(0),
        })
    }

    fn frame(&mut self) -> Result<&mut Frame> {
        self.frames.last_mut().ok_or(Error::TooDeep)
    }

    fn scope(&self) -> usize {
        self.frames.last().map_or(ROOT, |frame| frame.scope)
    }

    fn step(&mut self) -> Result<()> {
        self.steps += 1;
        if self.steps <= MOST_STEPS { Ok(()) } else { Err(Error::TooLong) }
    }

    const fn cut(&self, value: u64) -> u64 {
        if self.has_long_integers { value } else { value as u32 as u64 }
    }

    fn load_node(&mut self, node: usize) -> Result<Value> {
        match self.tree.node(node).what {
            What::Value(value) => Ok(value),
            What::Field(field) => self.read_field(&field),
            What::PartOfBuffer { buffer, at, bits } => self.read_part_of_buffer(buffer, at, bits),
            _ => Ok(Value::Node(node)),
        }
    }

    fn read_part_of_buffer(&mut self, buffer: heap::Id, at: usize, bits: usize) -> Result<Value> {
        if bits <= 64 {
            return Ok(Value::Integer(get_bits(self.heap.bytes(buffer), at, bits)));
        }
        let mut part = Vec::new();
        part.try_reserve_exact(bits.div_ceil(8)).map_err(|_| Error::NoMemory)?;
        let bytes = self.heap.bytes(buffer);
        part.extend((0..bits.div_ceil(8)).map(|byte| get_bits(bytes, at + byte * 8, 8) as u8));
        Ok(Value::Buffer(self.heap.add(Content::Bytes(part))?))
    }

    fn load(&mut self, target: Target) -> Result<Value> {
        match target {
            Target::Node(node) => self.load_node(node),
            Target::Variable { frame, slot } => {
                Ok(self.frames.get(frame).ok_or(Error::NotAValue)?.variables[slot % VARIABLES])
            }
            Target::Element(id, index) => {
                if let Some(&byte) = self.heap.bytes(id).get(index) {
                    return Ok(Value::Integer(byte.into()));
                }
                let value = *self.heap.values(id).get(index).ok_or(Error::NotAValue)?;
                self.resolved(value)
            }
        }
    }

    /// What a name in a package means is known when somebody asks for it.
    fn resolved(&mut self, value: Value) -> Result<Value> {
        let Value::Name(id) = value else { return Ok(value) };
        let (scope, path) = self.heap.path(id).ok_or(Error::NotAValue)?;
        let name = path.names().last().copied().unwrap_or_default();
        let node = self.tree.find(scope, &path).ok_or(Error::NoObject(name))?;
        if matches!(self.tree.node(node).what, What::Method { .. }) {
            return Ok(Value::Node(node));
        }
        self.load_node(node)
    }

    fn store(&mut self, target: Target, value: Value) -> Result<()> {
        match target {
            Target::Node(node) => self.store_node(node, value),
            Target::Variable { frame, slot } => {
                let before = self.frames.get(frame).ok_or(Error::NotAValue)?.variables[slot % VARIABLES];
                if let (Value::Reference(other), true) = (before, slot >= FIRST_ARGUMENT) {
                    return self.store(other, value);
                }
                let copy = self.heap.copy(value, DEEPEST_PACKAGE)?;
                self.frames[frame].variables[slot % VARIABLES] = copy;
                Ok(())
            }
            Target::Element(id, index) => {
                if index < self.heap.bytes(id).len() {
                    let byte = self.integer(value)? as u8;
                    self.heap.bytes_mut(id)[index] = byte;
                    return Ok(());
                }
                let copy = self.heap.copy(value, DEEPEST_PACKAGE)?;
                *self.heap.values_mut(id).get_mut(index).ok_or(Error::NotAValue)? = copy;
                Ok(())
            }
        }
    }

    /// What has a kind keeps it, and what is stored becomes that kind.
    fn store_node(&mut self, node: usize, value: Value) -> Result<()> {
        match self.tree.node(node).what {
            What::Field(field) => {
                let bytes = self.bytes_of(value)?;
                self.write_field(&field, &bytes)
            }
            What::PartOfBuffer { buffer, at, bits } => {
                let bytes = self.bytes_of(value)?;
                let whole = self.heap.bytes_mut(buffer);
                (0..bits).step_by(8).for_each(|done| {
                    let part = (bits - done).min(8);
                    set_bits(whole, at + done, part, get_bits(&bytes, done, part));
                });
                Ok(())
            }
            What::Value(Value::Integer(_)) => {
                let value = self.integer(value)?;
                self.tree.set(node, What::Value(Value::Integer(value)));
                Ok(())
            }
            What::Value(Value::Buffer(id)) if !self.heap.bytes(id).is_empty() => {
                let bytes = self.bytes_of(value)?;
                let own = self.heap.bytes_mut(id);
                own.iter_mut()
                    .zip(bytes.iter().copied().chain(core::iter::repeat(0)))
                    .for_each(|(to, byte)| *to = byte);
                Ok(())
            }
            What::Value(_) => {
                let copy = self.heap.copy(value, DEEPEST_PACKAGE)?;
                self.tree.set(node, What::Value(copy));
                Ok(())
            }
            _ => Err(Error::NotAField),
        }
    }

    fn followed(&mut self, value: Value) -> Result<Value> {
        match value {
            Value::Reference(target) => self.load(target),
            other => Ok(other),
        }
    }

    fn integer(&mut self, value: Value) -> Result<u64> {
        const LONGEST: usize = 8;
        Ok(match self.followed(value)? {
            Value::Integer(value) => self.cut(value),
            Value::Buffer(id) => {
                let len = if self.has_long_integers { LONGEST } else { LONGEST / 2 };
                get_bits(self.heap.bytes(id), 0, len * 8)
            }
            Value::Text(id) => operations::integer_in_text(self.heap.bytes(id)),
            // Some firmware reads variables that it never set.
            Value::None => 0,
            _ => return Err(Error::NotAValue),
        })
    }

    fn bytes_of(&mut self, value: Value) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        match self.followed(value)? {
            Value::Integer(value) => {
                bytes.try_reserve(8).map_err(|_| Error::NoMemory)?;
                bytes.extend(value.to_le_bytes());
            }
            Value::Buffer(id) | Value::Text(id) => {
                let own = self.heap.bytes(id);
                bytes.try_reserve_exact(own.len()).map_err(|_| Error::NoMemory)?;
                bytes.extend_from_slice(own);
            }
            _ => return Err(Error::NotAValue),
        }
        Ok(bytes)
    }

    fn value_of(&mut self, data: &Data) -> Result<Value> {
        Ok(match data {
            Data::None => Value::None,
            Data::Integer(value) => Value::Integer(*value),
            Data::Text(text) | Data::Path(text) => Value::Text(self.heap.bytes_of(text.as_bytes())?),
            Data::Buffer(bytes) => Value::Buffer(self.heap.bytes_of(bytes)?),
            Data::Package(parts) => {
                let mut values = Vec::new();
                values.try_reserve_exact(parts.len()).map_err(|_| Error::NoMemory)?;
                for part in parts {
                    values.push(self.value_of(part)?);
                }
                Value::Package(self.heap.add(Content::Values(values))?)
            }
        })
    }

    fn data_of(&mut self, value: Value, depth: usize) -> Result<Data> {
        if depth == 0 {
            return Err(Error::TooDeep);
        }
        let value = self.followed(value)?;
        Ok(match value {
            Value::None => Data::None,
            Value::Integer(value) => Data::Integer(value),
            Value::Text(id) => Data::Text(String::from_utf8_lossy(self.heap.bytes(id)).into_owned()),
            Value::Buffer(id) => Data::Buffer(self.bytes_of(Value::Buffer(id))?),
            Value::Node(node) => Data::Path(self.tree.path_of(node)),
            Value::Name(_) => match self.resolved(value) {
                Ok(value) => self.data_of(value, depth - 1)?,
                Err(_) => Data::None,
            },
            Value::Package(id) => {
                let mut parts = Vec::new();
                for index in 0..self.heap.values(id).len() {
                    let part = self.heap.values(id)[index];
                    parts.try_reserve(1).map_err(|_| Error::NoMemory)?;
                    parts.push(self.data_of(part, depth - 1)?);
                }
                Data::Package(parts)
            }
            Value::Reference(_) => Data::None,
        })
    }
}
