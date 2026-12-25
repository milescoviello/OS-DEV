use crate::ast::{ClassId, Node};
use crate::heap::{Callable, Kind, ScopeId};
use crate::machine::Machine;
use crate::value::Value;
use crate::{Eval, Host};

impl<H: Host> Machine<H> {
    pub fn new_class(&mut self, id: ClassId, scope: ScopeId) -> Eval {
        let class = self.ast.class(id);
        let parent = match class.parent {
            Some(parent) => match self.evaluate(parent, scope)? {
                Value::Function(id) | Value::Native(id) => Some(id),
                _ => None,
            },
            None => None,
        };
        let methods = self.heap.new_object(Kind::Plain)?;
        if let Some(inherited) = parent.and_then(|parent| self.heap.object(parent).callable().methods) {
            self.heap.copy_entries(inherited, methods)?;
        }
        let mut at = 0;
        while let Some(method) = self.ast.item(class.methods, at) {
            at += 1;
            let Node::Function(function) = self.ast.node(method) else { continue };
            let declared = self.ast.function(function);
            let Some(key) = declared.key else { continue };
            let name = self.key(key, scope)?;
            let method = self.new_function(function, scope)?;
            self.heap.callable_mut(method).super_class = parent;
            match declared.accessor {
                Some(accessor) => self.define_accessor(methods, name, accessor, Value::Function(method))?,
                None => self.heap.set(methods, name, Value::Function(method))?,
            }
        }
        let made = self.heap.new_object(Kind::Function)?;
        *self.heap.callable_mut(made) = Callable {
            function: class.constructor,
            scope: Some(scope),
            methods: Some(methods),
            super_class: parent,
            parent,
            class: Some(id),
            ..Callable::default()
        };
        let value = Value::Function(made);
        if let Some(name) = class.name {
            self.heap.define(scope, name, value)?;
        }
        let mut at = 0;
        while let Some(property) = self.ast.item(class.statics, at) {
            at += 1;
            if let Node::Property { key, value, .. } = self.ast.node(property) {
                let name = self.key(key, scope)?;
                let value = self.evaluate(value, scope)?;
                let statics = self.statics(made)?;
                self.heap.set(statics, name, value)?;
            }
        }
        Ok(value)
    }
}
