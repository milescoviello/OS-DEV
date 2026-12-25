use crate::heap::{Kind, ObjectId, Str};
use crate::machine::Machine;
use crate::value::Value;
use crate::{Eval, Host, MAX_PROTOTYPES, Stop, names};

const MAX_PROXIES: usize = 4_000_000;

pub struct Name {
    bytes: [u8; 32],
    len: usize,
}

impl core::ops::Deref for Name {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl<H: Host> Machine<H> {
    /// A copy, so that a `match` on it does not borrow the heap. No built-in name is as long as the ones it cuts.
    pub fn name(&self, name: Str) -> Name {
        let text = self.heap.text(name);
        let mut bytes = [0; 32];
        let len = text.len().min(bytes.len());
        bytes[..len].copy_from_slice(&text[..len]);
        Name { bytes, len }
    }

    pub fn accessor(&self, value: Value) -> Option<ObjectId> {
        self.heap.of_kind(value, Kind::Accessor)
    }

    pub fn new_accessor(&mut self, getter: Value, setter: Value) -> Result<ObjectId, Stop> {
        let id = self.heap.new_object(Kind::Accessor)?;
        self.heap.extend(id, &[getter, setter])?;
        Ok(id)
    }

    pub fn read(&mut self, stored: Value, receiver: Value) -> Eval {
        let Some(accessor) = self.accessor(stored) else { return Ok(stored) };
        match self.heap.values(accessor)[0] {
            Value::Undefined => Ok(Value::Undefined),
            getter => self.call(getter, receiver, &[]),
        }
    }

    fn write_accessor(&mut self, accessor: ObjectId, receiver: Value, value: Value) -> Result<(), Stop> {
        match self.heap.values(accessor)[1] {
            Value::Undefined => Ok(()),
            setter => self.call(setter, receiver, &[value]).map(drop),
        }
    }

    pub fn prototypes(&self, id: ObjectId) -> impl Iterator<Item = ObjectId> {
        let next = |&id: &ObjectId| self.heap.object(id).prototype;
        core::iter::successors(self.heap.object(id).prototype, next).take(MAX_PROTOTYPES)
    }

    pub fn inherited(&mut self, id: ObjectId, name: Str, receiver: Value) -> Result<Option<Value>, Stop> {
        let stored = self.prototypes(id).find_map(|id| self.heap.get(id, name));
        stored.map(|stored| self.read(stored, receiver)).transpose()
    }

    pub fn has_property(&self, id: ObjectId, name: Str) -> bool {
        self.heap.get(id, name).is_some() || self.prototypes(id).any(|id| self.heap.get(id, name).is_some())
    }

    pub fn own_or_inherited(&mut self, id: ObjectId, name: Str) -> Result<Option<Value>, Stop> {
        let receiver = Value::Object(id);
        match self.heap.get(id, name) {
            Some(stored) => self.read(stored, receiver).map(Some),
            None => self.inherited(id, name, receiver),
        }
    }

    pub fn put(&mut self, id: ObjectId, name: Str, value: Value) -> Result<(), Stop> {
        let own = self.heap.get(id, name);
        let inherited = || self.prototypes(id).find_map(|id| self.heap.get(id, name));
        let accessor = match own {
            Some(own) => self.accessor(own),
            None => inherited().and_then(|stored| self.accessor(stored)),
        };
        match accessor {
            Some(accessor) => self.write_accessor(accessor, Value::Object(id), value),
            None => self.heap.set(id, name, value),
        }
    }

    pub fn put_own(&mut self, id: ObjectId, name: Str, value: Value) -> Result<(), Stop> {
        match self.heap.get(id, name).and_then(|own| self.accessor(own)) {
            Some(accessor) => self.write_accessor(accessor, Value::Object(id), value),
            None => self.heap.set(id, name, value),
        }
    }

    pub fn without_proxies(&self, mut value: Value) -> Value {
        for _ in 0..MAX_PROTOTYPES {
            let Some(proxy) = self.heap.of_kind(value, Kind::Proxy) else { break };
            value = self.heap.values(proxy)[0];
        }
        value
    }

    fn trap(&self, proxy: ObjectId, name: Str) -> Option<Value> {
        let Value::Object(handler) = self.heap.values(proxy)[1] else { return None };
        self.heap.get(handler, name).filter(|&trap| self.heap.is_callable(trap))
    }

    pub fn put_through_proxy(&mut self, proxy: ObjectId, name: Str, value: Value) -> Result<(), Stop> {
        let (target, this) = (self.heap.values(proxy)[0], Value::Object(proxy));
        if let Some(trap) = self.trap(proxy, names::SET) {
            return self.call(trap, this, &[target, Value::String(name), value, this]).map(drop);
        }
        if let Value::Object(target) = target { self.heap.set(target, name, value) } else { Ok(()) }
    }

    fn get_through_proxy(&mut self, proxy: ObjectId, name: Str) -> Eval {
        let this = Value::Object(proxy);
        if let Some(trap) = self.trap(proxy, names::GET) {
            return self.call(trap, this, &[self.heap.values(proxy)[0], Value::String(name), this]);
        }
        let mut target = self.heap.values(proxy)[0];
        for _ in 0..MAX_PROXIES {
            match self.heap.of_kind(target, Kind::Proxy) {
                Some(inner) if self.trap(inner, names::GET).is_none() => target = self.heap.values(inner)[0],
                _ => break,
            }
        }
        self.member(target, name)
    }

    pub fn static_member(&self, id: ObjectId, name: Str) -> Option<Value> {
        let parent = |&id: &ObjectId| self.heap.object(id).callable().parent;
        core::iter::successors(Some(id), parent).find_map(|id| {
            let statics = self.heap.object(id).callable().statics?;
            self.heap.get(statics, name)
        })
    }

    pub fn prototype_of_function(&mut self, id: ObjectId) -> Result<ObjectId, Stop> {
        if let Some(prototype) = self.heap.object(id).callable().prototype {
            return Ok(prototype);
        }
        let prototype = self.heap.new_object(Kind::Plain)?;
        self.heap.callable_mut(id).prototype = Some(prototype);
        Ok(prototype)
    }

    pub fn member(&mut self, receiver: Value, name: Str) -> Eval {
        match receiver {
            Value::String(text) if &*self.name(name) == b"length" => Ok(text.len().into()),
            Value::Array(id) => {
                if &*self.name(name) == b"length" {
                    return Ok(self.heap.values(id).len().into());
                }
                let details = self.heap.object(id).match_details;
                Ok(details.and_then(|details| self.heap.get(details, name)).unwrap_or(Value::Undefined))
            }
            Value::Function(id) => match &*self.name(name) {
                b"prototype" => self.prototype_of_function(id).map(Value::Object),
                b"name" => {
                    let callable = self.heap.object(id).callable();
                    let name = callable.class.and_then(|class| self.ast.class(class).name);
                    let name = name.or_else(|| self.ast.function(callable.function?).name);
                    Ok(Value::String(name.unwrap_or(Str::EMPTY)))
                }
                _ => Ok(self.static_member(id, name).unwrap_or(Value::Undefined)),
            },
            Value::Native(id) => Ok(self.static_member(id, name).unwrap_or(Value::Undefined)),
            Value::Object(id) => self.object_member(id, name),
            _ => Ok(Value::Undefined),
        }
    }

    fn object_member(&mut self, id: ObjectId, name: Str) -> Eval {
        let text = self.name(name);
        let object = self.heap.object(id);
        let len = object.values.len();
        if &*text == b"__proto__" && object.kind != Kind::Proxy {
            return Ok(object.prototype.map_or(Value::Null, Value::Object));
        }
        match (object.kind, &*text) {
            (Kind::Proxy, _) => return self.get_through_proxy(id, name),
            (Kind::Map, b"size") => return Ok((len / 2).into()),
            (Kind::Set, b"size") => return Ok(len.into()),
            (Kind::Bytes, b"length" | b"byteLength") | (Kind::ArrayBuffer, b"byteLength") => {
                return Ok(self.heap.bytes(id).len().into());
            }
            (Kind::Bytes, b"buffer") => return Ok(object.values.first().copied().unwrap_or(Value::Undefined)),
            (Kind::Bytes, b"BYTES_PER_ELEMENT") => return Ok(1.into()),
            (Kind::Regex, b"lastIndex") => {
                return Ok(object.regex.as_ref().map_or(0, |state| state.last_index).into());
            }
            (Kind::Element, _) => return self.element_member(id, &text),
            (_, b"title") if self.document == Some(id) => {
                let title = self.host.title();
                return self.heap.string(&title).map(Value::String);
            }
            _ => {}
        }
        if let Some(value) = self.own_or_inherited(id, name)? {
            return Ok(value);
        }
        if &*text != b"constructor" {
            return Ok(Value::Undefined);
        }
        Ok(match self.heap.object(id).constructor {
            Some(class) if self.heap.object(class).callable().native.is_some() => Value::Native(class),
            Some(class) => Value::Function(class),
            None => Value::Undefined,
        })
    }
}
