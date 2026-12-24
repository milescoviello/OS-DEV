use crate::heap::{Kind, ObjectId, Str};
use crate::library::{first_two, nth};
use crate::machine::Machine;
use crate::value::Value;
use crate::{Eval, Host, Stop, names};

const NEEDS_DESCRIPTOR: Stop = Stop::Failed("Object.defineProperty(obj, key, descriptor)");
const NEEDS_DESCRIPTORS: Stop = Stop::Failed("Object.defineProperties(obj, descriptors)");

impl<H: Host> Machine<H> {
    fn with_properties(&self, value: Value) -> Option<ObjectId> {
        if let Value::Object(id) = value { Some(id).filter(|&id| self.heap.object(id).has_properties()) } else { None }
    }

    fn list_properties(&mut self, value: Value, entry: fn(&mut Self, ObjectId, Str) -> Eval) -> Eval {
        let value = self.without_proxies(value);
        let made = self.heap.new_array(&[])?;
        let Some(id) = self.with_properties(value) else { return Ok(made) };
        let mut keys = self.keys(value);
        while let Some(Value::String(key)) = self.next(&mut keys)? {
            let entry = entry(self, id, key)?;
            self.push_onto(made, entry)?;
        }
        Ok(made)
    }

    fn own_value(&mut self, id: ObjectId, key: Str) -> Eval {
        let stored = self.heap.get(id, key).unwrap_or(Value::Undefined);
        self.read(stored, Value::Object(id))
    }

    pub fn object_keys(&mut self, arguments: &[Value]) -> Eval {
        self.list_properties(nth(arguments, 0), |_, _, key| Ok(key.into()))
    }

    pub fn object_values(&mut self, arguments: &[Value]) -> Eval {
        self.list_properties(nth(arguments, 0), Self::own_value)
    }

    pub fn object_entries(&mut self, arguments: &[Value]) -> Eval {
        self.list_properties(nth(arguments, 0), |engine, id, key| {
            let value = engine.own_value(id, key)?;
            engine.heap.new_array(&[key.into(), value])
        })
    }

    pub fn make_object(&mut self, arguments: &[Value]) -> Eval {
        match nth(arguments, 0) {
            value if value.is_object() => Ok(value),
            _ => self.heap.new_object(Kind::Plain).map(Value::Object),
        }
    }

    pub fn object_from_entries(&mut self, arguments: &[Value]) -> Eval {
        let made = self.heap.new_object(Kind::Plain)?;
        let mut items = self.items(nth(arguments, 0))?;
        while let Some(item) = self.next(&mut items)? {
            let Value::Array(pair) = item else { continue };
            if let Some(&key) = self.heap.values(pair).first() {
                let key = self.as_key(key)?;
                self.heap.set(made, key, nth(self.heap.values(pair), 1))?;
            }
        }
        Ok(Value::Object(made))
    }

    pub fn object_assign(&mut self, arguments: &[Value]) -> Eval {
        let target = nth(arguments, 0);
        let Value::Object(into) = target else { return Ok(target) };
        for &source in arguments.iter().skip(1) {
            let source = self.without_proxies(source);
            let Some(from) = self.with_properties(source) else { continue };
            let mut keys = self.keys(source);
            while let Some(Value::String(key)) = self.next(&mut keys)? {
                let value = self.own_value(from, key)?;
                self.put_own(into, key, value)?;
            }
        }
        Ok(target)
    }

    pub fn object_freeze(&mut self, arguments: &[Value]) -> Eval {
        let value = nth(arguments, 0);
        if let Value::Object(id) = value {
            self.heap.object_mut(id).frozen = true;
        }
        Ok(value)
    }

    pub fn object_is_frozen(&mut self, arguments: &[Value]) -> Eval {
        Ok(match nth(arguments, 0) {
            Value::Object(id) => self.heap.object(id).frozen,
            _ => true,
        }
        .into())
    }

    pub fn object_is(&mut self, arguments: &[Value]) -> Eval {
        let (a, b) = first_two(arguments);
        Ok(match (a, b) {
            (Value::Number(a), Value::Number(b)) if a == 0.0 && b == 0.0 => {
                a.is_sign_negative() == b.is_sign_negative()
            }
            _ => self.heap.is_same_value(a, b),
        }
        .into())
    }

    pub fn object_has_own(&mut self, arguments: &[Value]) -> Eval {
        let (object, key) = first_two(arguments);
        if let Value::Array(id) = object {
            return self.array_has(id, key).map(Value::Bool);
        }
        let key = self.as_key(key)?;
        Ok(self.with_properties(object).is_some_and(|id| self.heap.get(id, key).is_some()).into())
    }

    fn define_property(&mut self, id: ObjectId, key: Str, descriptor: ObjectId) -> Result<(), Stop> {
        let function = |name| self.heap.get(descriptor, name).filter(|&value| self.heap.is_callable(value));
        let value = match (function(names::GET), function(names::SET)) {
            (None, None) => self.heap.get(descriptor, names::VALUE).unwrap_or(Value::Undefined),
            (getter, setter) => {
                let or_nothing = |function: Option<Value>| function.unwrap_or(Value::Undefined);
                Value::Object(self.new_accessor(or_nothing(getter), or_nothing(setter))?)
            }
        };
        self.heap.set(id, key, value)
    }

    pub fn object_define_property(&mut self, arguments: &[Value]) -> Eval {
        let id = self.with_properties(nth(arguments, 0)).ok_or(NEEDS_DESCRIPTOR)?;
        let Value::Object(descriptor) = nth(arguments, 2) else { return Err(NEEDS_DESCRIPTOR) };
        let key = self.as_key(nth(arguments, 1))?;
        self.define_property(id, key, descriptor)?;
        Ok(Value::Object(id))
    }

    pub fn object_define_properties(&mut self, arguments: &[Value]) -> Eval {
        let (object, descriptors) = first_two(arguments);
        let id = self.with_properties(object).ok_or(NEEDS_DESCRIPTORS)?;
        let from = self.with_properties(descriptors).ok_or(NEEDS_DESCRIPTORS)?;
        let mut keys = self.keys(descriptors);
        while let Some(Value::String(key)) = self.next(&mut keys)? {
            let Some(Value::Object(descriptor)) = self.heap.get(from, key) else { return Err(NEEDS_DESCRIPTOR) };
            self.define_property(id, key, descriptor)?;
        }
        Ok(object)
    }

    fn descriptor(&mut self, id: ObjectId, key: Str) -> Eval {
        let Some(stored) = self.heap.get(id, key) else { return Ok(Value::Undefined) };
        let made = self.heap.new_object(Kind::Plain)?;
        if let Some(accessor) = self.accessor(stored) {
            self.heap.set(made, names::GET, self.heap.values(accessor)[0])?;
            self.heap.set(made, names::SET, self.heap.values(accessor)[1])?;
        } else {
            self.heap.set(made, names::VALUE, stored)?;
            self.heap.set(made, names::WRITABLE, true.into())?;
        }
        self.heap.set(made, names::ENUMERABLE, true.into())?;
        self.heap.set(made, names::CONFIGURABLE, true.into())?;
        Ok(Value::Object(made))
    }

    pub fn object_descriptor(&mut self, arguments: &[Value]) -> Eval {
        let (object, key) = first_two(arguments);
        let Some(id) = self.with_properties(object) else { return Ok(Value::Undefined) };
        let key = self.as_key(key)?;
        self.descriptor(id, key)
    }

    pub fn object_descriptors(&mut self, arguments: &[Value]) -> Eval {
        let object = nth(arguments, 0);
        let made = self.heap.new_object(Kind::Plain)?;
        if let Some(id) = self.with_properties(object) {
            let mut keys = self.keys(object);
            while let Some(Value::String(key)) = self.next(&mut keys)? {
                let descriptor = self.descriptor(id, key)?;
                self.heap.set(made, key, descriptor)?;
            }
        }
        Ok(Value::Object(made))
    }

    pub fn object_create(&mut self, arguments: &[Value]) -> Eval {
        let (prototype, descriptors) = first_two(arguments);
        let made = self.heap.new_object(Kind::Plain)?;
        if let Value::Object(prototype) = prototype {
            self.heap.object_mut(made).prototype = Some(prototype);
        }
        if self.with_properties(descriptors).is_some() {
            self.object_define_properties(&[Value::Object(made), descriptors])?;
        }
        Ok(Value::Object(made))
    }

    pub fn object_prototype(&mut self, arguments: &[Value]) -> Eval {
        Ok(match nth(arguments, 0) {
            Value::Object(id) | Value::Function(id) => {
                self.heap.object(id).prototype.map_or(Value::Null, Value::Object)
            }
            _ => Value::Null,
        })
    }

    pub fn object_set_prototype(&mut self, arguments: &[Value]) -> Eval {
        let (object, prototype) = first_two(arguments);
        if let Value::Object(id) = object {
            self.heap.object_mut(id).prototype = if let Value::Object(id) = prototype { Some(id) } else { None };
        }
        Ok(object)
    }

    pub fn reflect_get(&mut self, arguments: &[Value]) -> Eval {
        let (object, key) = first_two(arguments);
        let key = self.as_key(key)?;
        self.member(object, key)
    }

    pub fn reflect_has(&mut self, arguments: &[Value]) -> Eval {
        let (object, key) = first_two(arguments);
        let key = self.as_key(key)?;
        Ok(self.with_properties(object).is_some_and(|id| self.has_property(id, key)).into())
    }

    pub fn reflect_set(&mut self, arguments: &[Value]) -> Eval {
        let (object, key) = first_two(arguments);
        let Some(id) = self.with_properties(object) else { return Ok(false.into()) };
        let key = self.as_key(key)?;
        self.put_own(id, key, nth(arguments, 2))?;
        Ok(true.into())
    }

    pub fn reflect_delete(&mut self, arguments: &[Value]) -> Eval {
        let (object, key) = first_two(arguments);
        let Value::Object(id) = object else { return Ok(false.into()) };
        let key = self.as_key(key)?;
        Ok(self.heap.delete(id, key).into())
    }
}
