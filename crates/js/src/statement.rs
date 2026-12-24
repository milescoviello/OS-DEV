use core::ops::ControlFlow;

use crate::assign::Mode;
use crate::ast::{ForHead, List, LoopScopes, Node, NodeId};
use crate::heap::{ScopeId, Str};
use crate::machine::Machine;
use crate::value::Value;
use crate::{Host, Stop};

const MAX_TURNS: u32 = 5_000_000;
const TOO_MANY_TURNS: Stop = Stop::Failed("loop limit");

#[derive(Clone, Copy)]
pub enum Flow {
    Normal,
    Return(Value),
    Break(Option<Str>),
    Continue(Option<Str>),
}

type Run = Result<Flow, Stop>;

#[derive(Clone, Copy)]
struct Try {
    block: NodeId,
    name: Option<Str>,
    handler: Option<NodeId>,
    finally: Option<NodeId>,
}

#[derive(Clone, Copy)]
struct Each {
    target: NodeId,
    over: NodeId,
    keys: bool,
    body: NodeId,
    label: Option<Str>,
    scopes: LoopScopes,
}

impl<H: Host> Machine<H> {
    pub fn statement(&mut self, id: NodeId, scope: ScopeId) -> Run {
        self.nested("statements too deeply nested", |engine| engine.run_node(id, scope))
    }

    fn run_node(&mut self, id: NodeId, scope: ScopeId) -> Run {
        match self.ast.node(id) {
            Node::Block { statements, has_scope } => {
                let scope = if has_scope { self.heap.new_scope(Some(scope))? } else { scope };
                return self.statements(statements, scope);
            }
            Node::Variables { declarations, block_scoped } => self.variables(declarations, block_scoped, scope)?,
            Node::If { test, yes, no } => {
                if self.evaluate(test, scope)?.is_truthy() {
                    return self.statement(yes, scope);
                }
                if let Some(no) = no {
                    return self.statement(no, scope);
                }
            }
            Node::While { test, body, label, test_first } => {
                return self.while_loop(test, body, label, test_first, scope);
            }
            Node::For { head, body, label, scopes } => return self.for_loop(head, body, label, scopes, scope),
            Node::ForEach { target, over, keys, body, label, scopes } => {
                return self.for_each(Each { target, over, keys, body, label, scopes }, scope);
            }
            Node::Switch { value, cases } => return self.switch(value, cases, scope),
            Node::Try { block, name, handler, finally } => {
                return self.attempt(Try { block, name, handler, finally }, scope);
            }
            Node::Function(function) => {
                if let Some(name) = self.ast.function(function).name {
                    let function = self.new_function(function, scope)?;
                    self.heap.define(scope, name, Value::Function(function))?;
                }
            }
            Node::Throw(value) => return Err(Stop::Thrown(self.evaluate(value, scope)?)),
            Node::Return(None) => return Ok(Flow::Return(Value::Undefined)),
            Node::Return(Some(value)) => return self.evaluate(value, scope).map(Flow::Return),
            Node::Break(label) => return Ok(Flow::Break(label)),
            Node::Continue(label) => return Ok(Flow::Continue(label)),
            Node::Expression(value) => drop(self.evaluate(value, scope)?),
            _ => drop(self.evaluate(id, scope)?),
        }
        Ok(Flow::Normal)
    }

    pub fn statements(&mut self, list: List, scope: ScopeId) -> Run {
        for wants_functions in [true, false] {
            let mut at = 0;
            while let Some(statement) = self.ast.item(list, at) {
                at += 1;
                let is_function = matches!(self.ast.node(statement), Node::Function(_));
                if is_function == wants_functions {
                    match self.statement(statement, scope)? {
                        Flow::Normal => {}
                        flow => return Ok(flow),
                    }
                }
            }
        }
        Ok(Flow::Normal)
    }

    pub fn declare(&mut self, scope: ScopeId, name: Str) -> Result<(), Stop> {
        if self.heap.own_variable(scope, name).is_some() {
            return Ok(());
        }
        self.heap.define(scope, name, Value::Undefined)
    }

    fn variables(&mut self, declarations: List, block_scoped: bool, scope: ScopeId) -> Result<(), Stop> {
        let into = if block_scoped { scope } else { self.heap.function_scope(scope) };
        let mut at = 0;
        while let Some(declaration) = self.ast.item(declarations, at) {
            at += 1;
            let Node::Declaration { name, pattern, value } = self.ast.node(declaration) else { continue };
            if value.is_none() && pattern.is_none() && !block_scoped {
                self.declare(into, name)?;
                continue;
            }
            let value = match value {
                Some(value) => self.evaluate(value, scope)?,
                None => Value::Undefined,
            };
            match pattern {
                Some(pattern) => self.bind(pattern, value, into, Mode::Define)?,
                None => self.heap.define(into, name, value)?,
            }
        }
        Ok(())
    }

    fn turn(&mut self, body: NodeId, label: Option<Str>, scope: ScopeId) -> Result<ControlFlow<Flow>, Stop> {
        let flow = self.statement(body, scope)?;
        let is_here = |target: Option<Str>| match (target, label) {
            (Some(target), Some(label)) => self.heap.is_same(target, label),
            (target, _) => target.is_none(),
        };
        Ok(match flow {
            Flow::Normal => ControlFlow::Continue(()),
            Flow::Break(target) if is_here(target) => ControlFlow::Break(Flow::Normal),
            Flow::Continue(target) if is_here(target) => ControlFlow::Continue(()),
            flow => ControlFlow::Break(flow),
        })
    }

    fn while_loop(&mut self, test: NodeId, body: NodeId, label: Option<Str>, test_first: bool, scope: ScopeId) -> Run {
        for turn in 0..MAX_TURNS {
            if (test_first || turn > 0) && !self.evaluate(test, scope)?.is_truthy() {
                return Ok(Flow::Normal);
            }
            if let ControlFlow::Break(flow) = self.turn(body, label, scope)? {
                return Ok(flow);
            }
        }
        Err(TOO_MANY_TURNS)
    }

    fn for_loop(&mut self, head: ForHead, body: NodeId, label: Option<Str>, scopes: LoopScopes, scope: ScopeId) -> Run {
        let outer = self.heap.new_scope(Some(scope))?;
        if let Some(start) = head.start {
            self.statement(start, outer)?;
        }
        for _ in 0..MAX_TURNS {
            let inner = if scopes == LoopScopes::PerTurn { self.heap.fork_scope(outer)? } else { outer };
            if let Some(test) = head.test
                && !self.evaluate(test, inner)?.is_truthy()
            {
                return Ok(Flow::Normal);
            }
            if let ControlFlow::Break(flow) = self.turn(body, label, inner)? {
                return Ok(flow);
            }
            if inner != outer {
                self.heap.join_scope(inner, outer);
            }
            if let Some(step) = head.step {
                self.evaluate(step, outer)?;
            }
        }
        Err(TOO_MANY_TURNS)
    }

    fn for_each(&mut self, each: Each, scope: ScopeId) -> Run {
        let over = self.evaluate(each.over, scope)?;
        let mut items = if each.keys { self.keys(over) } else { self.items(over)? };
        let mut inner = if each.scopes == LoopScopes::One { self.heap.new_scope(Some(scope))? } else { scope };
        let mode = if each.scopes == LoopScopes::None { Mode::Assign } else { Mode::Define };
        while let Some(value) = self.next(&mut items)? {
            if each.scopes == LoopScopes::PerTurn {
                inner = self.heap.new_scope(Some(scope))?;
            }
            self.bind(each.target, value, inner, mode)?;
            if let ControlFlow::Break(flow) = self.turn(each.body, each.label, inner)? {
                return Ok(flow);
            }
        }
        Ok(Flow::Normal)
    }

    fn switch(&mut self, value: NodeId, cases: List, scope: ScopeId) -> Run {
        let value = self.evaluate(value, scope)?;
        let scope = self.heap.new_scope(Some(scope))?;
        let (mut chosen, mut default) = (None, None);
        let mut at = 0;
        while let Some(case) = self.ast.item(cases, at) {
            if let Node::Case { test: Some(test), .. } = self.ast.node(case) {
                let known = self.evaluate(test, scope)?;
                if self.heap.is_equal(value, known) {
                    chosen = Some(at);
                    break;
                }
            } else {
                default = Some(at);
            }
            at += 1;
        }
        let Some(mut at) = chosen.or(default) else { return Ok(Flow::Normal) };
        while let Some(case) = self.ast.item(cases, at) {
            at += 1;
            let Node::Case { body, .. } = self.ast.node(case) else { continue };
            match self.statements(body, scope)? {
                Flow::Normal => {}
                Flow::Break(None) => return Ok(Flow::Normal),
                flow => return Ok(flow),
            }
        }
        Ok(Flow::Normal)
    }

    pub fn caught(&mut self, stop: Stop) -> Result<Value, Stop> {
        match stop {
            Stop::Thrown(value) => Ok(value),
            Stop::Failed(message) => self.heap.string(message.as_bytes()).map(Value::String),
            Stop::OutOfMemory => Err(stop),
        }
    }

    fn attempt(&mut self, attempt: Try, scope: ScopeId) -> Run {
        let mut result = self.statement(attempt.block, scope);
        if let (Err(stop), Some(handler)) = (result, attempt.handler) {
            let error = self.caught(stop)?;
            let scope = self.heap.new_scope(Some(scope))?;
            if let Some(name) = attempt.name {
                self.heap.define(scope, name, error)?;
            }
            result = self.statement(handler, scope);
        }
        if let Some(finally) = attempt.finally
            && !matches!(result, Err(Stop::OutOfMemory))
        {
            match self.statement(finally, scope)? {
                Flow::Normal => {}
                flow => return Ok(flow),
            }
        }
        result
    }
}
