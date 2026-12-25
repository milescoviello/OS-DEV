use alloc::boxed::Box;
use alloc::vec::Vec;
use core::num::NonZeroU32;

use crate::Stop;
use crate::ast::{ClassId, FunctionId};
use crate::names;
use crate::native::Native;
use crate::regex::Regex;
use crate::value::Value;

macro_rules! ids {
    ($($name:ident),*) => {$(
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub struct $name(NonZeroU32);

        impl $name {
            pub fn new(index: usize) -> Option<Self> {
                u32::try_from(index + 1).ok().and_then(NonZeroU32::new).map(Self)
            }

            pub fn index(self) -> usize {
                self.0.get() as usize - 1
            }
        }
    )*};
}
pub(crate) use ids;

ids!(ObjectId, ScopeId, BufferId);

#[derive(Clone, Copy, Debug)]
pub struct Str {
    start: u32,
    len: u32,
}

impl Str {
    pub const EMPTY: Self = Self { start: 0, len: 0 };

    pub const fn at(start: usize, len: usize) -> Self {
        Self { start: start as u32, len: len as u32 }
    }

    pub fn len(self) -> usize {
        self.len as usize
    }

    pub fn is_empty(self) -> bool {
        self.len == 0
    }

    pub fn slice(self, start: usize, end: usize) -> Self {
        debug_assert!(start <= end && end <= self.len());
        Self { start: self.start + start as u32, len: (end - start) as u32 }
    }

    fn range(self) -> core::ops::Range<usize> {
        self.start as usize..(self.start + self.len) as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Plain,
    Array,
    Function,
    Map,
    Set,
    Regex,
    Date,
    Element,
    ClassList,
    Canvas,
    Bound,
    Accessor,
    Proxy,
    Promise,
    ArrayBuffer,
    Bytes,
}

pub struct RegexState {
    pub regex: Regex,
    pub last_index: i32,
}

#[derive(Clone, Copy, Default)]
pub struct Callable {
    pub function: Option<FunctionId>,
    pub scope: Option<ScopeId>,
    pub native: Option<Native>,
    pub methods: Option<ObjectId>,
    pub super_class: Option<ObjectId>,
    pub parent: Option<ObjectId>,
    pub class: Option<ClassId>,
    pub statics: Option<ObjectId>,
    pub prototype: Option<ObjectId>,
}

pub struct Object {
    pub kind: Kind,
    pub frozen: bool,
    pub keys: Vec<Str>,
    pub values: Vec<Value>,
    pub prototype: Option<ObjectId>,
    pub constructor: Option<ObjectId>,
    pub match_details: Option<ObjectId>,
    pub bytes: Option<BufferId>,
    pub callable: Option<Box<Callable>>,
    pub regex: Option<Box<RegexState>>,
}

impl Object {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            frozen: false,
            keys: Vec::new(),
            values: Vec::new(),
            prototype: None,
            constructor: None,
            match_details: None,
            bytes: None,
            callable: None,
            regex: None,
        }
    }

    pub fn has_properties(&self) -> bool {
        matches!(self.kind, Kind::Plain | Kind::Regex | Kind::Canvas)
    }

    pub fn callable(&self) -> Callable {
        self.callable.as_deref().copied().unwrap_or_default()
    }
}

pub struct Scope {
    pub names: Vec<Str>,
    pub values: Vec<Value>,
    pub parent: Option<ScopeId>,
    pub is_function: bool,
}

pub struct Heap {
    text: Vec<u8>,
    objects: Vec<Object>,
    scopes: Vec<Scope>,
    buffers: Vec<Vec<u8>>,
    used: usize,
    limit: usize,
}

const START: usize = 4;

fn charge(used: &mut usize, limit: usize, bytes: usize) -> Result<(), Stop> {
    *used = used.checked_add(bytes).filter(|&used| used <= limit).ok_or(Stop::OutOfMemory)?;
    Ok(())
}

fn push<T>(items: &mut Vec<T>, item: T, used: &mut usize, limit: usize) -> Result<(), Stop> {
    if items.len() == items.capacity() {
        let more = items.len().max(START);
        charge(used, limit, more.saturating_mul(size_of::<T>()))?;
        items.try_reserve_exact(more).map_err(|_| Stop::OutOfMemory)?;
    }
    items.push(item);
    Ok(())
}

pub fn copy<T: Copy>(items: &[T]) -> Result<Vec<T>, Stop> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(items.len()).map_err(|_| Stop::OutOfMemory)?;
    copy.extend_from_slice(items);
    Ok(copy)
}

impl Heap {
    pub fn empty(limit: usize) -> Self {
        Self { text: Vec::new(), objects: Vec::new(), scopes: Vec::new(), buffers: Vec::new(), used: 0, limit }
    }

    pub fn add_names(&mut self) -> Result<(), Stop> {
        names::ALL.iter().try_for_each(|name| self.string(name.as_bytes()).map(drop))
    }

    fn charge(&mut self, bytes: usize) -> Result<(), Stop> {
        charge(&mut self.used, self.limit, bytes)
    }

    fn reserve_text(&mut self, len: usize) -> Result<Str, Stop> {
        self.charge(len)?;
        self.text.try_reserve(len).map_err(|_| Stop::OutOfMemory)?;
        Ok(Str::at(self.text.len(), len))
    }

    pub fn text(&self, text: Str) -> &[u8] {
        &self.text[text.range()]
    }

    pub fn string(&mut self, text: &[u8]) -> Result<Str, Stop> {
        let place = self.reserve_text(text.len())?;
        self.text.extend_from_slice(text);
        Ok(place)
    }

    pub fn join(&mut self, parts: &[Str]) -> Result<Str, Stop> {
        let len = parts.iter().try_fold(0_usize, |len, part| len.checked_add(part.len())).ok_or(Stop::OutOfMemory)?;
        let place = self.reserve_text(len)?;
        for part in parts {
            self.text.extend_from_within(part.range());
        }
        Ok(place)
    }

    pub fn cycle_text(&mut self, pattern: Str, len: usize) -> Result<Str, Stop> {
        let place = self.reserve_text(len)?;
        for _ in 0..len.checked_div(pattern.len()).unwrap_or(0) {
            self.text.extend_from_within(pattern.range());
        }
        self.text.extend_from_within(pattern.slice(0, len.checked_rem(pattern.len()).unwrap_or(0)).range());
        Ok(place)
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn map_text(&mut self, text: Str, change: fn(&mut [u8])) -> Result<Str, Stop> {
        let copy = self.join(&[text])?;
        change(&mut self.text[copy.range()]);
        Ok(copy)
    }

    pub fn is_same(&self, a: Str, b: Str) -> bool {
        a.len == b.len && (a.start == b.start || self.text(a) == self.text(b))
    }

    pub fn object(&self, id: ObjectId) -> &Object {
        &self.objects[id.index()]
    }

    pub fn object_mut(&mut self, id: ObjectId) -> &mut Object {
        &mut self.objects[id.index()]
    }

    pub fn new_object(&mut self, kind: Kind) -> Result<ObjectId, Stop> {
        push(&mut self.objects, Object::new(kind), &mut self.used, self.limit)?;
        ObjectId::new(self.objects.len() - 1).ok_or(Stop::OutOfMemory)
    }

    pub fn new_array(&mut self, values: &[Value]) -> Result<Value, Stop> {
        let array = self.new_object(Kind::Array)?;
        self.extend(array, values)?;
        Ok(Value::Array(array))
    }

    pub fn push_value(&mut self, id: ObjectId, value: Value) -> Result<(), Stop> {
        push(&mut self.objects[id.index()].values, value, &mut self.used, self.limit)
    }

    pub fn extend(&mut self, id: ObjectId, values: &[Value]) -> Result<(), Stop> {
        self.charge(size_of_val(values))?;
        let object = &mut self.objects[id.index()];
        object.values.try_reserve(values.len()).map_err(|_| Stop::OutOfMemory)?;
        object.values.extend_from_slice(values);
        Ok(())
    }

    pub fn splice(&mut self, id: ObjectId, start: usize, count: usize, values: &[Value]) -> Result<Vec<Value>, Stop> {
        let removed = copy(&self.object(id).values[start..start + count])?;
        self.charge(size_of_val(values))?;
        let known = &mut self.object_mut(id).values;
        known.try_reserve(values.len()).map_err(|_| Stop::OutOfMemory)?;
        known.splice(start..start + count, values.iter().copied());
        Ok(removed)
    }

    pub fn copy_entries(&mut self, from: ObjectId, to: ObjectId) -> Result<(), Stop> {
        let mut at = 0;
        while let Some(&key) = self.object(from).keys.get(at) {
            self.set(to, key, self.object(from).values[at])?;
            at += 1;
        }
        Ok(())
    }

    pub fn resize(&mut self, id: ObjectId, len: usize) -> Result<(), Stop> {
        let object = &mut self.objects[id.index()];
        let more = len.saturating_sub(object.values.capacity());
        if more > 0 {
            self.charge(more * size_of::<Value>())?;
        }
        let object = &mut self.objects[id.index()];
        object.values.try_reserve(len.saturating_sub(object.values.len())).map_err(|_| Stop::OutOfMemory)?;
        object.values.resize(len, Value::Undefined);
        Ok(())
    }

    pub fn position(&self, id: ObjectId, key: Str) -> Option<usize> {
        let object = self.object(id);
        object.has_properties().then(|| object.keys.iter().position(|&known| self.is_same(known, key)))?
    }

    pub fn get(&self, id: ObjectId, key: Str) -> Option<Value> {
        self.position(id, key).map(|at| self.object(id).values[at])
    }

    pub fn set(&mut self, id: ObjectId, key: Str, value: Value) -> Result<(), Stop> {
        if !self.object(id).has_properties() || self.object(id).frozen {
            return Ok(());
        }
        if let Some(at) = self.position(id, key) {
            self.object_mut(id).values[at] = value;
            return Ok(());
        }
        let object = &mut self.objects[id.index()];
        push(&mut object.keys, key, &mut self.used, self.limit)?;
        push(&mut object.values, value, &mut self.used, self.limit)
    }

    pub fn delete(&mut self, id: ObjectId, key: Str) -> bool {
        let Some(at) = self.position(id, key).filter(|_| !self.object(id).frozen) else { return false };
        let object = self.object_mut(id);
        object.keys.remove(at);
        object.values.remove(at);
        true
    }

    pub fn callable_mut(&mut self, id: ObjectId) -> &mut Callable {
        self.object_mut(id).callable.get_or_insert_default()
    }

    pub fn scope(&self, id: ScopeId) -> &Scope {
        &self.scopes[id.index()]
    }

    pub fn scope_mut(&mut self, id: ScopeId) -> &mut Scope {
        &mut self.scopes[id.index()]
    }

    pub fn new_scope(&mut self, parent: Option<ScopeId>) -> Result<ScopeId, Stop> {
        let scope = Scope { names: Vec::new(), values: Vec::new(), parent, is_function: false };
        push(&mut self.scopes, scope, &mut self.used, self.limit)?;
        ScopeId::new(self.scopes.len() - 1).ok_or(Stop::OutOfMemory)
    }

    pub fn fork_scope(&mut self, from: ScopeId) -> Result<ScopeId, Stop> {
        let fork = self.new_scope(self.scope(from).parent)?;
        for at in 0..self.scope(from).names.len() {
            let known = self.scope(from);
            self.define(fork, known.names[at], known.values[at])?;
        }
        Ok(fork)
    }

    pub fn join_scope(&mut self, fork: ScopeId, into: ScopeId) {
        for at in 0..self.scope(into).values.len() {
            self.scope_mut(into).values[at] = self.scope(fork).values[at];
        }
    }

    pub fn own_variable(&self, scope: ScopeId, name: Str) -> Option<usize> {
        self.scope(scope).names.iter().position(|&known| self.is_same(known, name))
    }

    pub fn define(&mut self, scope: ScopeId, name: Str, value: Value) -> Result<(), Stop> {
        if let Some(at) = self.own_variable(scope, name) {
            self.scope_mut(scope).values[at] = value;
            return Ok(());
        }
        let scope = &mut self.scopes[scope.index()];
        push(&mut scope.names, name, &mut self.used, self.limit)?;
        push(&mut scope.values, value, &mut self.used, self.limit)
    }

    pub fn find(&self, mut scope: ScopeId, name: Str) -> Option<(ScopeId, usize)> {
        loop {
            if let Some(at) = self.own_variable(scope, name) {
                return Some((scope, at));
            }
            scope = self.scope(scope).parent?;
        }
    }

    pub fn variable(&self, scope: ScopeId, name: Str) -> Option<Value> {
        self.find(scope, name).map(|(scope, at)| self.scope(scope).values[at])
    }

    pub fn function_scope(&self, mut scope: ScopeId) -> ScopeId {
        while !self.scope(scope).is_function
            && let Some(parent) = self.scope(scope).parent
        {
            scope = parent;
        }
        scope
    }

    pub fn new_buffer(&mut self, bytes: &[u8]) -> Result<BufferId, Stop> {
        self.charge(bytes.len())?;
        push(&mut self.buffers, copy(bytes)?, &mut self.used, self.limit)?;
        BufferId::new(self.buffers.len() - 1).ok_or(Stop::OutOfMemory)
    }

    pub fn bytes(&self, id: ObjectId) -> &[u8] {
        self.object(id).bytes.map_or(&[], |buffer| &self.buffers[buffer.index()])
    }

    pub fn bytes_mut(&mut self, id: ObjectId) -> &mut [u8] {
        match self.object(id).bytes {
            Some(buffer) => &mut self.buffers[buffer.index()],
            None => &mut [],
        }
    }
}
