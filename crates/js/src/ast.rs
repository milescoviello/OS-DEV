use alloc::vec::Vec;

use core::num::NonZeroU32;

use crate::Stop;
use crate::heap::{Str, ids};

ids!(NodeId, FunctionId, ClassId);

#[derive(Clone, Copy, Default)]
pub struct List {
    start: u32,
    len: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Accessor {
    Get,
    Set,
}

#[derive(Clone, Copy)]
pub enum Key {
    Named(Str),
    Computed(NodeId),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Binary {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Power,
    ShiftLeft,
    ShiftRight,
    ShiftRightUnsigned,
    BitAnd,
    BitOr,
    BitXor,
    Less,
    Greater,
    LessOrEqual,
    GreaterOrEqual,
    Equal,
    NotEqual,
    LooseEqual,
    LooseNotEqual,
    In,
    InstanceOf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Logical {
    And,
    Or,
    Nullish,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Assign {
    Plain,
    With(Binary),
    If(Logical),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Unary {
    Not,
    Minus,
    Plus,
    BitNot,
    TypeOf,
    Delete,
    Void,
}

#[derive(Clone, Copy)]
pub enum Node {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(Str),
    Regex { source: Str, flags: Str },
    Identifier(Str),
    This,
    Super,
    NewTarget,
    Array(List),
    Object(List),
    Property { key: Key, value: NodeId, accessor: Option<Accessor> },
    Spread(NodeId),
    Function(FunctionId),
    Class(ClassId),
    Call { callee: NodeId, arguments: List, optional: bool },
    New { callee: NodeId, arguments: List },
    Member { object: NodeId, name: Str, optional: bool },
    Index { object: NodeId, index: NodeId, optional: bool },
    Unary { operator: Unary, operand: NodeId },
    Update { target: NodeId, step: i8, prefix: bool },
    Binary { operator: Binary, left: NodeId, right: NodeId },
    Logical { operator: Logical, left: NodeId, right: NodeId },
    Assign { operator: Assign, target: NodeId, value: NodeId },
    Conditional { test: NodeId, yes: NodeId, no: NodeId },
    Yield { value: Option<NodeId>, all: bool },
    Await(NodeId),
    Parameter { name: Str, default: Option<NodeId>, rest: bool },
    Variables { declarations: List, block_scoped: bool },
    Declaration { name: Str, pattern: Option<NodeId>, value: Option<NodeId> },
    Block { statements: List, has_scope: bool },
    If { test: NodeId, yes: NodeId, no: Option<NodeId> },
    While { test: NodeId, body: NodeId, label: Option<Str>, test_first: bool },
    For { head: ForHead, body: NodeId, label: Option<Str>, scopes: LoopScopes },
    ForEach { target: NodeId, over: NodeId, keys: bool, body: NodeId, label: Option<Str>, scopes: LoopScopes },
    Switch { value: NodeId, cases: List },
    Case { test: Option<NodeId>, body: List },
    Try { block: NodeId, name: Option<Str>, handler: Option<NodeId>, finally: Option<NodeId> },
    Throw(NodeId),
    Return(Option<NodeId>),
    Break(Option<Str>),
    Continue(Option<Str>),
    Expression(NodeId),
}

#[derive(Clone, Copy)]
pub struct ForHead {
    pub start: Option<NodeId>,
    pub test: Option<NodeId>,
    pub step: Option<NodeId>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LoopScopes {
    None,
    One,
    PerTurn,
}

#[derive(Clone, Copy)]
pub struct Function {
    pub name: Option<Str>,
    pub key: Option<Key>,
    pub accessor: Option<Accessor>,
    pub parameters: List,
    pub body: NodeId,
    pub variables: Names,
    pub is_arrow: bool,
    pub is_generator: bool,
    pub is_async: bool,
    pub uses_arguments: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Names {
    start: u32,
    len: u32,
}

#[derive(Clone, Copy)]
pub struct Class {
    pub name: Option<Str>,
    pub parent: Option<NodeId>,
    pub constructor: Option<FunctionId>,
    pub methods: List,
    pub fields: List,
    pub statics: List,
}

#[derive(Default)]
pub struct Ast {
    nodes: Vec<Node>,
    lists: Vec<NodeId>,
    names: Vec<Str>,
    functions: Vec<Function>,
    classes: Vec<Class>,
}

fn add<T>(items: &mut Vec<T>, more: &[T]) -> Result<(u32, u32), Stop>
where
    T: Copy,
{
    let start = u32::try_from(items.len()).map_err(|_| Stop::OutOfMemory)?;
    items.try_reserve(more.len()).map_err(|_| Stop::OutOfMemory)?;
    items.extend_from_slice(more);
    Ok((start, more.len() as u32))
}

impl Ast {
    pub fn add(&mut self, node: Node) -> Result<NodeId, Stop> {
        add(&mut self.nodes, &[node])?;
        NodeId::new(self.nodes.len() - 1).ok_or(Stop::OutOfMemory)
    }

    pub fn add_list(&mut self, items: &[NodeId]) -> Result<List, Stop> {
        add(&mut self.lists, items).map(|(start, len)| List { start, len })
    }

    pub fn add_names(&mut self, names: &[Str]) -> Result<Names, Stop> {
        add(&mut self.names, names).map(|(start, len)| Names { start, len })
    }

    pub fn add_function(&mut self, function: Function) -> Result<FunctionId, Stop> {
        add(&mut self.functions, &[function])?;
        FunctionId::new(self.functions.len() - 1).ok_or(Stop::OutOfMemory)
    }

    pub fn add_class(&mut self, class: Class) -> Result<ClassId, Stop> {
        add(&mut self.classes, &[class])?;
        ClassId::new(self.classes.len() - 1).ok_or(Stop::OutOfMemory)
    }

    pub fn node(&self, id: NodeId) -> Node {
        self.nodes[id.index()]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.index()]
    }

    pub fn item(&self, list: List, at: usize) -> Option<NodeId> {
        self.items(list).get(at).copied()
    }

    pub fn is_empty(&self, list: List) -> bool {
        list.len == 0
    }

    pub fn items(&self, list: List) -> &[NodeId] {
        &self.lists[list.start as usize..(list.start + list.len) as usize]
    }

    pub fn names(&self, names: Names) -> &[Str] {
        &self.names[names.start as usize..(names.start + names.len) as usize]
    }

    pub fn function(&self, id: FunctionId) -> Function {
        self.functions[id.index()]
    }

    pub fn function_mut(&mut self, id: FunctionId) -> &mut Function {
        &mut self.functions[id.index()]
    }

    pub fn class(&self, id: ClassId) -> Class {
        self.classes[id.index()]
    }

    pub fn function_count(&self) -> usize {
        self.functions.len()
    }
}
