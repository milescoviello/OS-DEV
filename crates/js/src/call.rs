use alloc::vec::Vec;

use crate::assign::Mode;
use crate::ast::{Function, List, Node, NodeId};
use crate::heap::{Kind, ObjectId, ScopeId, Str, copy};
use crate::library::nth;
use crate::library::promise::State;
use crate::machine::Machine;
use crate::parser::push;
use crate::statement::Flow;
use crate::value::Value;
use crate::{Eval, Host, Stop, names};

impl<H: Host> Machine<H> {
    pub fn arguments(&mut self, list: List, scope: ScopeId) -> Result<Vec<Value>, Stop> {
        let mut values = Vec::new();
        let mut at = 0;
        while let Some(item) = self.ast.item(list, at) {
            at += 1;
            if let Node::Spread(value) = self.ast.node(item) {
                let value = self.evaluate(value, scope)?;
                let mut items = self.items(value)?;
                while let Some(value) = self.next(&mut items)? {
                    push(&mut values, value)?;
                }
            } else {
                let value = self.evaluate(item, scope)?;
                push(&mut values, value)?;
            }
        }
        Ok(values)
    }

    pub fn call_node(&mut self, callee: NodeId, arguments: List, optional: bool, scope: ScopeId) -> Eval {
        match self.ast.node(callee) {
            Node::Super => {
                let arguments = self.arguments(arguments, scope)?;
                let parent = self.heap.variable(scope, names::SUPER).and_then(Value::object);
                let parent = parent.ok_or(Stop::Failed("super outside a derived constructor"))?;
                let this = self.heap.variable(scope, names::THIS).unwrap_or(Value::Undefined);
                self.call_super(parent, this, &arguments).map(|()| Value::Undefined)
            }
            Node::Member { object, name, .. } if matches!(self.ast.node(object), Node::Super) => {
                let arguments = self.arguments(arguments, scope)?;
                let method = self.super_method(scope, name).ok_or(Stop::Failed("no such super method"))?;
                let this = self.heap.variable(scope, names::THIS).unwrap_or(Value::Undefined);
                self.call(method, this, &arguments)
            }
            Node::Member { object, name, optional: maybe_nothing } => {
                let receiver = self.evaluate(object, scope)?;
                if maybe_nothing && receiver.is_nullish() {
                    return Ok(Value::Undefined);
                }
                let arguments = self.arguments(arguments, scope)?;
                self.call_method(receiver, name, &arguments, optional || maybe_nothing)
            }
            Node::Index { object, index, optional: maybe_nothing } => {
                let receiver = self.evaluate(object, scope)?;
                if maybe_nothing && receiver.is_nullish() {
                    return Ok(Value::Undefined);
                }
                let index = self.evaluate(index, scope)?;
                if matches!(index, Value::String(_) | Value::Symbol(..)) {
                    let arguments = self.arguments(arguments, scope)?;
                    let name = self.as_key(index)?;
                    return self.call_method(receiver, name, &arguments, optional || maybe_nothing);
                }
                let function = self.at(receiver, index)?;
                self.call_with(function, receiver, arguments, optional, scope)
            }
            _ => {
                let function = self.evaluate(callee, scope)?;
                self.call_with(function, Value::Undefined, arguments, optional, scope)
            }
        }
    }

    fn call_with(&mut self, function: Value, this: Value, arguments: List, optional: bool, scope: ScopeId) -> Eval {
        if optional && function.is_nullish() {
            return Ok(Value::Undefined);
        }
        let arguments = self.arguments(arguments, scope)?;
        self.call(function, this, &arguments)
    }

    fn call_super(&mut self, parent: ObjectId, this: Value, arguments: &[Value]) -> Result<(), Stop> {
        let Some(native) = self.heap.object(parent).callable().native else {
            return self.call(Value::Function(parent), this, arguments).map(drop);
        };
        let made = self.call_native(native, arguments)?;
        if let (Value::Object(this), Value::Object(made)) = (this, made) {
            self.heap.copy_entries(made, this)?;
        }
        Ok(())
    }

    fn call_method(&mut self, receiver: Value, name: Str, arguments: &[Value], optional: bool) -> Eval {
        let text = self.name(name);
        match receiver {
            Value::String(string) => return self.string_method(string, &text, arguments),
            Value::Array(id) => return self.array_method(id, &text, arguments),
            Value::Number(_) | Value::Bool(_) => return self.number_method(receiver, &text, arguments),
            Value::Function(_) | Value::Native(_) => {
                if let Some(result) = self.function_method(receiver, &text, arguments)? {
                    return Ok(result);
                }
                let function = self.member(receiver, name)?;
                if !function.is_nullish() {
                    return self.call(function, receiver, arguments);
                }
            }
            Value::Object(id) => match self.heap.object(id).kind {
                Kind::Bytes => return self.bytes_method(id, &text, arguments),
                Kind::Map => return self.map_method(id, &text, arguments),
                Kind::Set => return self.set_method(id, &text, arguments),
                Kind::Promise => return self.promise_method(id, &text, arguments),
                Kind::Regex => return self.regex_method(id, &text, arguments),
                Kind::Date => return self.date_method(id, &text, arguments),
                Kind::Element => return self.element_method(id, &text, arguments),
                Kind::ClassList => return self.class_list_method(id, &text, arguments),
                Kind::Canvas => return self.canvas_method(id, &text, arguments),
                Kind::Bound => {
                    if let Some(result) = self.function_method(receiver, &text, arguments)? {
                        return Ok(result);
                    }
                }
                _ => {
                    let function = self.member(receiver, name)?;
                    if !function.is_nullish() {
                        return self.call(function, receiver, arguments);
                    }
                    match &*text {
                        b"toString" => return self.as_text(receiver).map(Value::String),
                        b"valueOf" => return Ok(receiver),
                        b"hasOwnProperty" | b"propertyIsEnumerable" => {
                            let name = self.as_key(nth(arguments, 0))?;
                            return Ok(self.heap.get(id, name).is_some().into());
                        }
                        _ => {}
                    }
                }
            },
            _ => {}
        }
        if optional { Ok(Value::Undefined) } else { Err(Stop::Failed("no such method")) }
    }

    fn function_method(&mut self, function: Value, name: &[u8], arguments: &[Value]) -> Result<Option<Value>, Stop> {
        let (this, rest) = arguments.split_first().map_or((Value::Undefined, arguments), |(&this, rest)| (this, rest));
        match name {
            b"call" => self.call(function, this, rest).map(Some),
            b"apply" => {
                let arguments = self.values_of(nth(rest, 0))?;
                self.call(function, this, &arguments).map(Some)
            }
            b"bind" => {
                let bound = self.heap.new_object(Kind::Bound)?;
                self.heap.extend(bound, &[function, this])?;
                self.heap.extend(bound, rest)?;
                Ok(Some(Value::Object(bound)))
            }
            _ => Ok(None),
        }
    }

    pub fn call(&mut self, callee: Value, this: Value, arguments: &[Value]) -> Eval {
        match callee {
            Value::Function(id) => self.nested("max call depth", |engine| engine.call_function(id, this, arguments)),
            Value::Native(id) => match self.heap.object(id).callable().native {
                Some(native) => self.call_native(native, arguments),
                None => Ok(Value::Undefined),
            },
            Value::Object(id) if self.heap.object(id).kind == Kind::Bound => self.nested("max call depth", |engine| {
                let mut bound = copy(engine.heap.values(id))?;
                bound.try_reserve(arguments.len()).map_err(|_| Stop::OutOfMemory)?;
                bound.extend_from_slice(arguments);
                engine.call(bound[0], bound[1], &bound[2..])
            }),
            _ => Err(Stop::Failed("not a function")),
        }
    }

    fn call_function(&mut self, id: ObjectId, this: Value, arguments: &[Value]) -> Eval {
        let callable = self.heap.object(id).callable();
        let Some(function) = callable.function else {
            if let Some(parent) = callable.parent {
                self.call_super(parent, this, arguments)?;
            }
            return Ok(Value::Undefined);
        };
        let function = self.ast.function(function);
        if !function.is_async {
            return self.run_function(id, function, this, arguments);
        }
        match self.run_function(id, function, this, arguments) {
            Ok(value) if self.heap.of_kind(value, Kind::Promise).is_some() => Ok(value),
            Ok(value) => self.new_promise(State::Fulfilled(value)),
            Err(stop) => {
                let reason = self.caught(stop)?;
                self.new_promise(State::Rejected(reason))
            }
        }
    }

    fn run_function(&mut self, id: ObjectId, function: Function, this: Value, arguments: &[Value]) -> Eval {
        let callable = self.heap.object(id).callable();
        let scope = self.heap.new_scope(callable.scope)?;
        self.heap.scope_mut(scope).is_function = true;
        if !function.is_arrow {
            self.heap.define(scope, names::THIS, this)?;
            if let Some(parent) = callable.super_class {
                self.heap.define(scope, names::SUPER, self.function_value(parent))?;
            }
        }
        self.bind_parameters(function.parameters, arguments, scope)?;
        if function.uses_arguments && self.heap.own_variable(scope, names::ARGUMENTS).is_none() {
            let arguments = self.heap.new_array(arguments)?;
            self.heap.define(scope, names::ARGUMENTS, arguments)?;
        }
        for at in 0..self.ast.names(function.variables).len() {
            self.declare(scope, self.ast.names(function.variables)[at])?;
        }
        if !function.is_generator {
            return Ok(match self.statement(function.body, scope)? {
                Flow::Return(value) => value,
                _ => Value::Undefined,
            });
        }
        let generated = self.heap.new_object(Kind::Array)?;
        let outer = self.generated.replace(generated);
        let result = self.statement(function.body, scope);
        self.generated = outer;
        result.map(|_| Value::Array(generated))
    }

    pub fn function_value(&self, id: ObjectId) -> Value {
        if self.heap.object(id).callable().native.is_some() { Value::Native(id) } else { Value::Function(id) }
    }

    fn bind_parameters(&mut self, parameters: List, arguments: &[Value], scope: ScopeId) -> Result<(), Stop> {
        let mut at = 0;
        while let Some(parameter) = self.ast.item(parameters, at) {
            let value = arguments.get(at).copied().unwrap_or(Value::Undefined);
            match self.ast.node(parameter) {
                Node::Parameter { name, rest: true, .. } => {
                    let rest = self.heap.new_array(arguments.get(at..).unwrap_or(&[]))?;
                    self.heap.define(scope, name, rest)?;
                }
                Node::Parameter { name, default, .. } => {
                    let value = match (value, default) {
                        (Value::Undefined, Some(default)) => self.evaluate(default, scope)?,
                        _ => value,
                    };
                    self.heap.define(scope, name, value)?;
                }
                _ => self.bind(parameter, value, scope, Mode::Define)?,
            }
            at += 1;
        }
        Ok(())
    }

    pub fn construct(&mut self, class: Value, arguments: &[Value]) -> Eval {
        let id = match class {
            Value::Function(id) => id,
            Value::Native(id) => {
                let made = self.call(class, Value::Undefined, arguments)?;
                if let Value::Object(made) = made {
                    self.heap.object_mut(made).constructor.get_or_insert(id);
                }
                return Ok(made);
            }
            _ => return Err(Stop::Failed("not a constructor")),
        };
        let instance = self.heap.new_object(Kind::Plain)?;
        self.heap.object_mut(instance).constructor = Some(id);
        match self.heap.object(id).callable().methods {
            Some(methods) => self.heap.copy_entries(methods, instance)?,
            None => self.heap.object_mut(instance).prototype = Some(self.prototype_of_function(id)?),
        }
        let this = Value::Object(instance);
        let outer = core::mem::replace(&mut self.new_target, class);
        let result = self.set_fields(id, this).and_then(|()| self.call(class, this, arguments));
        self.new_target = outer;
        Ok(match result? {
            made @ (Value::Object(_) | Value::Array(_)) => made,
            _ => this,
        })
    }

    fn set_fields(&mut self, class: ObjectId, this: Value) -> Result<(), Stop> {
        self.nested("max call depth", |engine| {
            let callable = engine.heap.object(class).callable();
            if let Some(parent) = callable.parent {
                engine.set_fields(parent, this)?;
            }
            let Some(fields) = callable.class.map(|class| engine.ast.class(class).fields) else { return Ok(()) };
            if engine.ast.is_empty(fields) {
                return Ok(());
            }
            let scope = engine.heap.new_scope(callable.scope)?;
            engine.heap.define(scope, names::THIS, this)?;
            let mut at = 0;
            while let Some(field) = engine.ast.item(fields, at) {
                engine.evaluate(field, scope)?;
                at += 1;
            }
            Ok(())
        })
    }
}
