use crate::heap::{Kind, ObjectId};
use crate::library::{first_two, nth};
use crate::machine::Machine;
use crate::value::Value;
use crate::{Eval, Host, Stop};

impl<H: Host> Machine<H> {
    fn entry(&self, id: ObjectId, key: Value, width: usize) -> Option<usize> {
        let mut keys = self.heap.values(id).iter().step_by(width);
        keys.position(|&known| self.heap.is_same_value(known, key)).map(|entry| entry * width)
    }

    fn set_entry(&mut self, map: ObjectId, key: Value, value: Value) -> Result<(), Stop> {
        match self.entry(map, key, 2) {
            Some(at) => {
                self.heap.object_mut(map).values[at + 1] = value;
                Ok(())
            }
            None => self.heap.extend(map, &[key, value]),
        }
    }

    fn add_entry(&mut self, set: ObjectId, value: Value) -> Result<(), Stop> {
        if self.entry(set, value, 1).is_some() { Ok(()) } else { self.heap.push_value(set, value) }
    }

    pub fn make_map(&mut self, arguments: &[Value]) -> Eval {
        let map = self.heap.new_object(Kind::Map)?;
        let mut items = self.items(nth(arguments, 0))?;
        while let Some(item) = self.next(&mut items)? {
            let Value::Array(pair) = item else { continue };
            let (key, value) = first_two(self.heap.values(pair));
            self.set_entry(map, key, value)?;
        }
        Ok(Value::Object(map))
    }

    pub fn make_set(&mut self, arguments: &[Value]) -> Eval {
        let set = self.heap.new_object(Kind::Set)?;
        let mut items = self.items(nth(arguments, 0))?;
        while let Some(item) = self.next(&mut items)? {
            self.add_entry(set, item)?;
        }
        Ok(Value::Object(set))
    }

    pub fn make_proxy(&mut self, arguments: &[Value]) -> Eval {
        let proxy = self.heap.new_object(Kind::Proxy)?;
        for at in 0..2 {
            let part = match nth(arguments, at) {
                part @ Value::Object(_) => part,
                _ => Value::Object(self.heap.new_object(Kind::Plain)?),
            };
            self.heap.push_value(proxy, part)?;
        }
        Ok(Value::Object(proxy))
    }

    fn list_entries(&mut self, id: ObjectId, width: usize, name: &[u8]) -> Eval {
        let made = self.heap.new_array(&[])?;
        for at in (0..self.heap.values(id).len()).step_by(width) {
            let values = self.heap.values(id);
            let (key, value) = (values[at], values[at + width - 1]);
            let item = match name {
                b"keys" => key,
                b"values" => value,
                _ => self.heap.new_array(&[key, value])?,
            };
            self.push_onto(made, item)?;
        }
        Ok(made)
    }

    fn collection_method(
        &mut self,
        id: ObjectId,
        width: usize,
        name: &[u8],
        arguments: &[Value],
    ) -> Result<Option<Value>, Stop> {
        let first = nth(arguments, 0);
        Ok(Some(match name {
            b"has" => self.entry(id, first, width).is_some().into(),
            b"delete" => {
                let entry = self.entry(id, first, width);
                if let Some(at) = entry {
                    self.heap.object_mut(id).values.drain(at..at + width);
                }
                entry.is_some().into()
            }
            b"clear" => {
                self.heap.object_mut(id).values.clear();
                Value::Undefined
            }
            b"forEach" => {
                let mut at = 0;
                while let Some(&key) = self.heap.values(id).get(at) {
                    let value = nth(self.heap.values(id), at + width - 1);
                    self.call(first, Value::Undefined, &[value, key, Value::Object(id)])?;
                    at += width;
                }
                Value::Undefined
            }
            b"keys" | b"values" | b"entries" => self.list_entries(id, width, name)?,
            _ => return Ok(None),
        }))
    }

    pub fn map_method(&mut self, id: ObjectId, name: &[u8], arguments: &[Value]) -> Eval {
        let (key, value) = first_two(arguments);
        match name {
            b"set" => self.set_entry(id, key, value).map(|()| Value::Object(id)),
            b"get" => Ok(self.entry(id, key, 2).map_or(Value::Undefined, |at| self.heap.values(id)[at + 1])),
            _ => self.collection_method(id, 2, name, arguments)?.ok_or(Stop::Failed("unknown Map method")),
        }
    }

    pub fn set_method(&mut self, id: ObjectId, name: &[u8], arguments: &[Value]) -> Eval {
        if name == b"add" {
            return self.add_entry(id, nth(arguments, 0)).map(|()| Value::Object(id));
        }
        self.collection_method(id, 1, name, arguments)?.ok_or(Stop::Failed("unknown Set method"))
    }
}
