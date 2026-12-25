use alloc::vec::Vec;

use crate::ast::{Assign, List, Node, NodeId};
use crate::evaluate::decides;
use crate::heap::{Kind, ObjectId, ScopeId, Str};
use crate::machine::Machine;
use crate::parser::push;
use crate::value::Value;
use crate::{Eval, Host, Stop, number};

const MAX_LENGTH: usize = 1 << 24;

#[derive(Clone, Copy)]
enum Place {
    Variable(Str),
    Member(Value, Str),
    Index(Value, Value),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Define,
    Assign,
}

impl<H: Host> Machine<H> {
    fn place(&mut self, target: NodeId, scope: ScopeId) -> Result<Place, Stop> {
        match self.ast.node(target) {
            Node::Identifier(name) => Ok(Place::Variable(name)),
            Node::Member { object, name, .. } => Ok(Place::Member(self.evaluate(object, scope)?, name)),
            Node::Index { object, index, .. } => {
                Ok(Place::Index(self.evaluate(object, scope)?, self.evaluate(index, scope)?))
            }
            _ => Err(Stop::Failed("invalid assignment target")),
        }
    }

    fn load_place(&mut self, place: Place, scope: ScopeId) -> Eval {
        match place {
            Place::Variable(name) => self.heap.variable(scope, name).ok_or(Stop::Failed("undefined variable")),
            Place::Member(object, name) => self.member(object, name),
            Place::Index(object, index) => self.at(object, index),
        }
    }

    fn store_place(&mut self, place: Place, value: Value, scope: ScopeId) -> Result<(), Stop> {
        match place {
            Place::Variable(name) => match self.heap.find(scope, name) {
                Some((scope, at)) => {
                    self.heap.scope_mut(scope).values[at] = value;
                    Ok(())
                }
                None => self.heap.define(scope, name, value),
            },
            Place::Member(object, name) => self.set_member(object, name, value),
            Place::Index(object, index) => self.set_at(object, index, value),
        }
    }

    pub fn assign(&mut self, operator: Assign, target: NodeId, value: NodeId, scope: ScopeId) -> Eval {
        if matches!(self.ast.node(target), Node::Array(_) | Node::Object(_)) && operator == Assign::Plain {
            let value = self.evaluate(value, scope)?;
            self.bind(target, value, scope, Mode::Assign)?;
            return Ok(value);
        }
        let place = self.place(target, scope)?;
        let value = match operator {
            Assign::Plain => self.evaluate(value, scope)?,
            Assign::With(operator) => {
                let known = self.load_place(place, scope)?;
                let value = self.evaluate(value, scope)?;
                self.binary(operator, known, value)?
            }
            Assign::If(operator) => {
                let known = self.load_place(place, scope)?;
                if decides(operator, known) {
                    return Ok(known);
                }
                self.evaluate(value, scope)?
            }
        };
        self.store_place(place, value, scope)?;
        Ok(value)
    }

    pub fn update(&mut self, target: NodeId, step: f64, prefix: bool, scope: ScopeId) -> Eval {
        let place = self.place(target, scope)?;
        let known = self.load_place(place, scope)?;
        let old = match (place, known) {
            (Place::Member(..) | Place::Index(..), Value::Undefined) => 0.0,
            _ => self.as_number(known)?,
        };
        self.store_place(place, (old + step).into(), scope)?;
        Ok(if prefix { old + step } else { old }.into())
    }

    fn set_length(&mut self, id: ObjectId, length: Value) -> Result<(), Stop> {
        let length = usize::try_from(self.as_int(length)?).unwrap_or(0);
        if length > MAX_LENGTH {
            return Err(Stop::Failed("array length too large"));
        }
        self.heap.resize(id, length)
    }

    pub fn set_member(&mut self, receiver: Value, name: Str, value: Value) -> Result<(), Stop> {
        let text = self.name(name);
        match receiver {
            Value::Array(id) if &*text == b"length" => self.set_length(id, value),
            Value::Function(id) => {
                if let (b"prototype", Value::Object(prototype)) = (&*text, value) {
                    self.heap.callable_mut(id).prototype = Some(prototype);
                    return Ok(());
                }
                let statics = self.statics(id)?;
                self.heap.set(statics, name, value)
            }
            Value::Object(id) => match (self.heap.object(id).kind, &*text) {
                (Kind::Proxy, _) => self.put_through_proxy(id, name, value),
                (Kind::Element, _) => self.set_element_member(id, name, value),
                (Kind::Plain, b"title") if self.document == Some(id) => {
                    let title = self.as_text(value)?;
                    self.host.set_title(self.heap.text(title));
                    Ok(())
                }
                (Kind::Regex, b"lastIndex") => {
                    let last_index = self.as_int(value)?;
                    if let Some(state) = self.heap.object_mut(id).regex.as_mut() {
                        state.last_index = last_index;
                    }
                    Ok(())
                }
                (_, b"__proto__") => {
                    self.heap.object_mut(id).prototype = if let Value::Object(id) = value { Some(id) } else { None };
                    Ok(())
                }
                _ => self.put(id, name, value),
            },
            _ => Ok(()),
        }
    }

    pub fn statics(&mut self, id: ObjectId) -> Result<ObjectId, Stop> {
        if let Some(statics) = self.heap.object(id).callable().statics {
            return Ok(statics);
        }
        let statics = self.heap.new_object(Kind::Plain)?;
        self.heap.callable_mut(id).statics = Some(statics);
        Ok(statics)
    }

    pub fn set_at(&mut self, receiver: Value, index: Value, value: Value) -> Result<(), Stop> {
        match receiver {
            Value::Array(id) => {
                let at = self.as_number(index)?;
                if at.is_nan() {
                    let name = self.as_key(index)?;
                    return self.set_member(receiver, name, value);
                }
                let at = usize::try_from(number::to_long(at)).ok().filter(|&at| at <= MAX_LENGTH);
                let at = at.ok_or(Stop::Failed("array index out of range"))?;
                if at == self.heap.values(id).len() {
                    return self.heap.push_value(id, value);
                }
                if at > self.heap.values(id).len() {
                    self.heap.resize(id, at + 1)?;
                }
                self.heap.object_mut(id).values[at] = value;
                Ok(())
            }
            Value::Object(id) if self.heap.object(id).kind == Kind::Bytes => {
                let at = usize::try_from(self.as_int(index)?).ok();
                let byte = number::to_long(self.as_number(value)?) as u8;
                if let Some(place) = at.and_then(|at| self.heap.bytes_mut(id).get_mut(at)) {
                    *place = byte;
                }
                Ok(())
            }
            _ => {
                let name = self.as_key(index)?;
                self.set_member(receiver, name, value)
            }
        }
    }

    pub fn bind(&mut self, pattern: NodeId, value: Value, scope: ScopeId, mode: Mode) -> Result<(), Stop> {
        self.nested("pattern too deeply nested", |engine| match engine.ast.node(pattern) {
            Node::Assign { target, value: default, .. } => {
                let value = if matches!(value, Value::Undefined) { engine.evaluate(default, scope)? } else { value };
                engine.bind(target, value, scope, mode)
            }
            Node::Identifier(name) if mode == Mode::Define => engine.heap.define(scope, name, value),
            Node::Array(items) => engine.bind_items(items, value, scope, mode),
            Node::Object(properties) => engine.bind_properties(properties, value, scope, mode),
            Node::Undefined => Ok(()),
            _ => {
                let place = engine.place(pattern, scope)?;
                engine.store_place(place, value, scope)
            }
        })
    }

    fn bind_items(&mut self, items: List, value: Value, scope: ScopeId, mode: Mode) -> Result<(), Stop> {
        let values = self.values_of(value)?;
        let mut at = 0;
        while let Some(item) = self.ast.item(items, at) {
            if let Node::Spread(rest) = self.ast.node(item) {
                let others = self.heap.new_array(values.get(at..).unwrap_or(&[]))?;
                return self.bind(rest, others, scope, mode);
            }
            let value = values.get(at).copied().unwrap_or(Value::Undefined);
            self.bind(item, value, scope, mode)?;
            at += 1;
        }
        Ok(())
    }

    fn bind_properties(&mut self, properties: List, value: Value, scope: ScopeId, mode: Mode) -> Result<(), Stop> {
        let mut taken = Vec::new();
        let mut at = 0;
        while let Some(property) = self.ast.item(properties, at) {
            at += 1;
            match self.ast.node(property) {
                Node::Spread(rest) => {
                    let others = self.heap.new_object(Kind::Plain)?;
                    self.copy_properties(value, others)?;
                    for &name in &taken {
                        self.heap.delete(others, name);
                    }
                    self.bind(rest, Value::Object(others), scope, mode)?;
                }
                Node::Property { key, value: target, .. } => {
                    let name = self.key(key, scope)?;
                    push(&mut taken, name)?;
                    let value = self.member(value, name)?;
                    self.bind(target, value, scope, mode)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}
