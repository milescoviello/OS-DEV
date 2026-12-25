use alloc::vec::Vec;

use crate::heap::{Kind, ObjectId};
use crate::library::nth;
use crate::machine::Machine;
use crate::parser::push;
use crate::value::Value;
use crate::{Eval, Host, Stop};

const MAX_DEPTH: usize = 64;

impl<H: Host> Machine<H> {
    pub fn structured_clone(&mut self, arguments: &[Value]) -> Eval {
        self.clone_value(nth(arguments, 0), &mut Vec::new(), 0)
    }

    fn clone_value(&mut self, value: Value, known: &mut Vec<(ObjectId, Value)>, depth: usize) -> Eval {
        if depth > MAX_DEPTH {
            return Err(Stop::Failed("structuredClone: structure too deep"));
        }
        let Some(id) = value.object() else { return Ok(value) };
        if self.heap.is_callable(value) {
            return Err(Stop::Failed("structuredClone: cannot clone a function"));
        }
        let kind = self.heap.object(id).kind;
        if !matches!(kind, Kind::Plain | Kind::Array) {
            return Err(Stop::Failed("structuredClone: value not cloneable"));
        }
        if let Some(&(_, made)) = known.iter().find(|&&(from, _)| from == id) {
            return Ok(made);
        }
        let into = self.heap.new_object(kind)?;
        let made = if kind == Kind::Array { Value::Array(into) } else { Value::Object(into) };
        push(known, (id, made))?;
        if kind == Kind::Array {
            for at in 0..self.heap.values(id).len() {
                let value = self.clone_value(nth(self.heap.values(id), at), known, depth + 1)?;
                self.heap.push_value(into, value)?;
            }
            return Ok(made);
        }
        let mut keys = self.keys(value);
        while let Some(Value::String(key)) = self.next(&mut keys)? {
            let value = self.heap.get(id, key).unwrap_or(Value::Undefined);
            let value = self.clone_value(value, known, depth + 1)?;
            self.heap.set(into, key, value)?;
        }
        Ok(made)
    }
}
