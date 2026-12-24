use crate::ast::{Accessor, Binary, FunctionId, Key, List, Logical, Node, NodeId, Unary};
use crate::heap::{Kind, ObjectId, ScopeId, Str};
use crate::library::promise;
use crate::machine::Machine;
use crate::value::Value;
use crate::{Eval, Host, MAX_DEPTH, Stop, names, number};

impl<H: Host> Machine<H> {
    pub fn nested<T>(
        &mut self,
        message: &'static str,
        run: impl FnOnce(&mut Self) -> Result<T, Stop>,
    ) -> Result<T, Stop> {
        self.depth += 1;
        let result = if self.depth > MAX_DEPTH { Err(Stop::Failed(message)) } else { run(self) };
        self.depth -= 1;
        result
    }

    pub fn evaluate(&mut self, id: NodeId, scope: ScopeId) -> Eval {
        self.nested("expression too deeply nested", |engine| engine.expression(id, scope))
    }

    fn expression(&mut self, id: NodeId, scope: ScopeId) -> Eval {
        Ok(match self.ast.node(id) {
            Node::Undefined => Value::Undefined,
            Node::Null => Value::Null,
            Node::Bool(value) => value.into(),
            Node::Number(number) => number.into(),
            Node::String(text) => text.into(),
            Node::Regex { source, flags } => return self.new_regex(source, flags).map(Value::Object),
            Node::Identifier(name) => {
                return self.heap.variable(scope, name).ok_or(Stop::Failed("undefined variable"));
            }
            Node::This => self.heap.variable(scope, names::THIS).unwrap_or(Value::Undefined),
            Node::Super => self.heap.variable(scope, names::SUPER).unwrap_or(Value::Undefined),
            Node::NewTarget => self.new_target,
            Node::Array(items) => {
                let values = self.arguments(items, scope)?;
                return self.heap.new_array(&values);
            }
            Node::Object(properties) => return self.object_literal(properties, scope),
            Node::Function(function) => return self.function_expression(function, scope),
            Node::Class(class) => return self.new_class(class, scope),
            Node::Call { callee, arguments, optional } => return self.call_node(callee, arguments, optional, scope),
            Node::New { callee, arguments } => {
                let class = self.evaluate(callee, scope)?;
                let arguments = self.arguments(arguments, scope)?;
                return self.construct(class, &arguments);
            }
            Node::Member { object, name, optional } => return self.member_node(object, name, optional, scope),
            Node::Index { object, index, optional } => {
                let receiver = self.evaluate(object, scope)?;
                if optional && receiver.is_nullish() {
                    return Ok(Value::Undefined);
                }
                let index = self.evaluate(index, scope)?;
                return self.at(receiver, index);
            }
            Node::Unary { operator, operand } => return self.unary(operator, operand, scope),
            Node::Update { target, step, prefix } => return self.update(target, f64::from(step), prefix, scope),
            Node::Binary { operator, left, right } => {
                let left = self.evaluate(left, scope)?;
                let right = self.evaluate(right, scope)?;
                return self.binary(operator, left, right);
            }
            Node::Logical { operator, left, right } => {
                let left = self.evaluate(left, scope)?;
                if decides(operator, left) { left } else { return self.evaluate(right, scope) }
            }
            Node::Assign { operator, target, value } => return self.assign(operator, target, value, scope),
            Node::Conditional { test, yes, no } => {
                let chosen = if self.evaluate(test, scope)?.is_truthy() { yes } else { no };
                return self.evaluate(chosen, scope);
            }
            Node::Yield { value, all } => return self.yielded(value, all, scope),
            Node::Await(value) => {
                let value = self.evaluate(value, scope)?;
                return self.awaited(value);
            }
            _ => return self.statement(id, scope).map(|_| Value::Undefined),
        })
    }

    fn member_node(&mut self, object: NodeId, name: Str, optional: bool, scope: ScopeId) -> Eval {
        if matches!(self.ast.node(object), Node::Super) {
            return Ok(self.super_method(scope, name).unwrap_or(Value::Undefined));
        }
        let receiver = self.evaluate(object, scope)?;
        if optional && receiver.is_nullish() { Ok(Value::Undefined) } else { self.member(receiver, name) }
    }

    pub fn super_method(&self, scope: ScopeId, name: Str) -> Option<Value> {
        let parent = self.heap.variable(scope, names::SUPER)?.object()?;
        self.heap.get(self.heap.object(parent).callable().methods?, name)
    }

    fn object_literal(&mut self, properties: List, scope: ScopeId) -> Eval {
        let object = self.heap.new_object(Kind::Plain)?;
        let mut at = 0;
        while let Some(property) = self.ast.item(properties, at) {
            at += 1;
            match self.ast.node(property) {
                Node::Spread(value) => {
                    let value = self.evaluate(value, scope)?;
                    self.copy_properties(value, object)?;
                }
                Node::Property { key: Key::Named(name), value, accessor: Some(accessor) } => {
                    let function = self.evaluate(value, scope)?;
                    self.define_accessor(object, name, accessor, function)?;
                }
                Node::Property { key, value, .. } => {
                    let key = self.key(key, scope)?;
                    let value = self.evaluate(value, scope)?;
                    self.heap.set(object, key, value)?;
                }
                _ => {}
            }
        }
        Ok(Value::Object(object))
    }

    pub fn key(&mut self, key: Key, scope: ScopeId) -> Result<Str, Stop> {
        match key {
            Key::Named(name) => Ok(name),
            Key::Computed(key) => {
                let key = self.evaluate(key, scope)?;
                self.as_key(key)
            }
        }
    }

    pub fn copy_properties(&mut self, from: Value, to: ObjectId) -> Result<(), Stop> {
        let Value::Object(source) = from else { return Ok(()) };
        let mut at = 0;
        while let Some(&key) = self.heap.object(source).keys.get(at) {
            let value = self.read(self.heap.values(source)[at], from)?;
            self.heap.set(to, key, value)?;
            at += 1;
        }
        Ok(())
    }

    pub fn define_accessor(
        &mut self,
        object: ObjectId,
        name: Str,
        accessor: Accessor,
        function: Value,
    ) -> Result<(), Stop> {
        let known = self.heap.get(object, name).and_then(|known| self.accessor(known));
        let mut pair =
            known.map_or([Value::Undefined; 2], |known| [self.heap.values(known)[0], self.heap.values(known)[1]]);
        pair[usize::from(accessor == Accessor::Set)] = function;
        let accessor = self.new_accessor(pair[0], pair[1])?;
        self.heap.set(object, name, Value::Object(accessor))
    }

    pub fn new_function(&mut self, function: FunctionId, scope: ScopeId) -> Result<ObjectId, Stop> {
        let id = self.heap.new_object(Kind::Function)?;
        let callable = self.heap.callable_mut(id);
        (callable.function, callable.scope) = (Some(function), Some(scope));
        Ok(id)
    }

    fn function_expression(&mut self, function: FunctionId, scope: ScopeId) -> Eval {
        let declared = self.ast.function(function);
        let Some(name) = declared.name.filter(|_| declared.key.is_none()) else {
            return self.new_function(function, scope).map(Value::Function);
        };
        let scope = self.heap.new_scope(Some(scope))?;
        let value = Value::Function(self.new_function(function, scope)?);
        self.heap.define(scope, name, value)?;
        Ok(value)
    }

    fn yielded(&mut self, value: Option<NodeId>, all: bool, scope: ScopeId) -> Eval {
        let value = match value {
            Some(value) => self.evaluate(value, scope)?,
            None => Value::Undefined,
        };
        match self.generated {
            Some(generated) if all => {
                let values = self.values_of(value)?;
                self.heap.extend(generated, &values)?;
            }
            Some(generated) => self.heap.push_value(generated, value)?,
            None => {}
        }
        Ok(Value::Undefined)
    }

    fn awaited(&mut self, value: Value) -> Eval {
        let value = self.adopt_thenable(value)?;
        match self.heap.of_kind(value, Kind::Promise).map(|promise| self.promise_state(promise)) {
            Some(promise::State::Rejected(reason)) => Err(Stop::Thrown(reason)),
            Some(promise::State::Fulfilled(value)) => Ok(value),
            Some(promise::State::Pending) => Ok(Value::Undefined),
            None => Ok(value),
        }
    }

    pub fn type_name(&self, value: Value) -> Str {
        match value {
            Value::Undefined => names::UNDEFINED,
            Value::Bool(_) => names::BOOLEAN,
            Value::Number(_) => names::NUMBER,
            Value::String(_) => names::STRING,
            Value::Symbol(..) => names::SYMBOL,
            _ if self.heap.is_callable(value) => names::FUNCTION,
            _ => names::OBJECT,
        }
    }

    fn unary(&mut self, operator: Unary, operand: NodeId, scope: ScopeId) -> Eval {
        if operator == Unary::Delete {
            return self.delete(operand, scope);
        }
        if operator == Unary::TypeOf
            && let Node::Identifier(name) = self.ast.node(operand)
            && self.heap.find(scope, name).is_none()
        {
            return Ok(names::UNDEFINED.into());
        }
        let value = self.evaluate(operand, scope)?;
        Ok(match operator {
            Unary::TypeOf => self.type_name(value).into(),
            Unary::Not => (!value.is_truthy()).into(),
            Unary::Minus => (-self.as_number(value)?).into(),
            Unary::Plus => self.as_number(value)?.into(),
            Unary::BitNot => (!number::to_int32(self.as_number(value)?)).into(),
            Unary::Void | Unary::Delete => Value::Undefined,
        })
    }

    fn delete(&mut self, operand: NodeId, scope: ScopeId) -> Eval {
        let (object, key) = match self.ast.node(operand) {
            Node::Member { object, name, .. } => (self.evaluate(object, scope)?, name.into()),
            Node::Index { object, index, .. } => (self.evaluate(object, scope)?, self.evaluate(index, scope)?),
            _ => return Ok(true.into()),
        };
        match self.without_proxies(object) {
            Value::Object(id) => {
                let key = self.as_key(key)?;
                self.heap.delete(id, key);
            }
            Value::Array(id) => {
                let at = usize::try_from(self.as_int(key)?).ok();
                if let Some(value) = at.and_then(|at| self.heap.object_mut(id).values.get_mut(at)) {
                    *value = Value::Undefined;
                }
            }
            _ => {}
        }
        Ok(true.into())
    }

    fn add(&mut self, left: Value, right: Value) -> Eval {
        let (left, right) = (self.as_primitive(left)?, self.as_primitive(right)?);
        let is_text = |value| matches!(value, Value::String(_) | Value::Symbol(..));
        if !is_text(left) && !is_text(right) {
            return Ok((self.as_number(left)? + self.as_number(right)?).into());
        }
        let parts = [self.as_text(left)?, self.as_text(right)?];
        self.heap.join(&parts).map(Value::String)
    }

    pub fn binary(&mut self, operator: Binary, left: Value, right: Value) -> Eval {
        match operator {
            Binary::Add => return self.add(left, right),
            Binary::Equal => return Ok(self.heap.is_equal(left, right).into()),
            Binary::NotEqual => return Ok((!self.heap.is_equal(left, right)).into()),
            Binary::LooseEqual => return Ok(self.is_loosely_equal(left, right)?.into()),
            Binary::LooseNotEqual => return Ok((!self.is_loosely_equal(left, right)?).into()),
            Binary::In => return self.is_in(left, right).map(Value::Bool),
            Binary::InstanceOf => return Ok(self.is_instance(left, right).into()),
            Binary::Less | Binary::Greater | Binary::LessOrEqual | Binary::GreaterOrEqual => {
                return self.compare(operator, left, right).map(Value::Bool);
            }
            _ => {}
        }
        let (x, y) = (self.as_number(left)?, self.as_number(right)?);
        let (bits, shift) = (number::to_int32(x), number::to_int32(y) as u32 & 31);
        Ok(match operator {
            Binary::Subtract => (x - y).into(),
            Binary::Multiply => (x * y).into(),
            Binary::Divide => (x / y).into(),
            Binary::Remainder => number::remainder(x, y).into(),
            Binary::Power => number::pow(x, y).into(),
            Binary::BitAnd => (bits & number::to_int32(y)).into(),
            Binary::BitOr => (bits | number::to_int32(y)).into(),
            Binary::BitXor => (bits ^ number::to_int32(y)).into(),
            Binary::ShiftLeft => (bits << shift).into(),
            Binary::ShiftRight => (bits >> shift).into(),
            _ => f64::from(bits as u32 >> shift).into(),
        })
    }

    fn compare(&mut self, operator: Binary, left: Value, right: Value) -> Result<bool, Stop> {
        use core::cmp::Ordering::{Greater, Less};
        let order = match (left, right) {
            (Value::String(left), Value::String(right)) => Some(self.heap.text(left).cmp(self.heap.text(right))),
            _ => self.as_number(left)?.partial_cmp(&self.as_number(right)?),
        };
        Ok(order.is_some_and(|order| match operator {
            Binary::Less => order == Less,
            Binary::Greater => order == Greater,
            Binary::LessOrEqual => order != Greater,
            _ => order != Less,
        }))
    }

    fn is_in(&mut self, key: Value, object: Value) -> Result<bool, Stop> {
        match self.without_proxies(object) {
            Value::Object(id) => {
                let key = self.as_key(key)?;
                Ok(self.has_property(id, key))
            }
            Value::Array(id) => {
                let at = self.as_number(key)?;
                Ok(at >= 0.0 && at < self.heap.values(id).len() as f64)
            }
            _ => Ok(false),
        }
    }

    fn is_instance(&self, value: Value, class: Value) -> bool {
        let (Value::Function(class) | Value::Native(class)) = class else { return false };
        if Some(class) == self.array_class {
            return matches!(value, Value::Array(_));
        }
        if Some(class) == self.object_class {
            return value.is_object();
        }
        let Value::Object(id) = value else { return false };
        let parent = |&id: &ObjectId| self.heap.object(id).callable().parent;
        let mut classes = core::iter::successors(self.heap.object(id).constructor, parent);
        let prototype = self.heap.object(class).callable().prototype;
        classes.any(|known| known == class) || prototype.is_some_and(|known| self.prototypes(id).any(|id| id == known))
    }

    pub fn at(&mut self, receiver: Value, index: Value) -> Eval {
        if matches!(receiver, Value::Array(_) | Value::String(_)) || self.heap.kind(receiver) == Some(Kind::Bytes) {
            let at = self.as_number(index)?;
            if !at.is_nan() {
                return self.element_at(receiver, number::to_int(at));
            }
        }
        let key = self.as_key(index)?;
        self.member(receiver, key)
    }

    fn element_at(&mut self, receiver: Value, at: i32) -> Eval {
        let Ok(at) = usize::try_from(at) else { return Ok(Value::Undefined) };
        Ok(match receiver {
            Value::Array(id) => self.heap.values(id).get(at).copied(),
            Value::Object(id) => self.heap.bytes(id).get(at).map(|&byte| i32::from(byte).into()),
            Value::String(text) => (at < text.len()).then(|| text.slice(at, at + 1).into()),
            _ => None,
        }
        .unwrap_or(Value::Undefined))
    }
}

pub fn decides(operator: Logical, left: Value) -> bool {
    match operator {
        Logical::And => !left.is_truthy(),
        Logical::Or => left.is_truthy(),
        Logical::Nullish => !left.is_nullish(),
    }
}
