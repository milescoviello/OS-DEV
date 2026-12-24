use alloc::vec::Vec;

use super::parse::{Node, Pattern, Repeat, Set};

const MAX_LENGTH: usize = 512;

pub enum Instruction {
    Byte(u8),
    Any,
    Class { set: Set, negated: bool },
    LineStart,
    LineEnd,
    WordEdge { inside: bool },
    Repeated(usize),
    Look { negated: bool, behind: usize, end: usize },
    LookEnd,
    Save(usize),
    Split { first: usize, second: usize },
    Jump(usize),
    Match,
}

pub struct Program(Vec<Instruction>);

impl core::ops::Deref for Program {
    type Target = [Instruction];

    fn deref(&self) -> &[Instruction] {
        &self.0
    }
}

struct Compiler<'a> {
    nodes: &'a [Node],
    out: Vec<Instruction>,
}

impl Program {
    pub fn new(pattern: &Pattern) -> Option<Self> {
        let mut compiler = Compiler { nodes: &pattern.nodes, out: Vec::new() };
        compiler.emit(Instruction::Save(0))?;
        compiler.node(pattern.root)?;
        compiler.emit(Instruction::Save(1))?;
        compiler.emit(Instruction::Match)?;
        Some(Self(compiler.out))
    }
}

impl Compiler<'_> {
    fn emit(&mut self, instruction: Instruction) -> Option<usize> {
        if self.out.len() == MAX_LENGTH {
            return None;
        }
        self.out.push(instruction);
        Some(self.out.len() - 1)
    }

    fn split(&self, body: usize, after: usize, lazy: bool) -> Instruction {
        let (first, second) = if lazy { (after, body) } else { (body, after) };
        Instruction::Split { first, second }
    }

    fn node(&mut self, node: usize) -> Option<()> {
        let nodes = self.nodes;
        match &nodes[node] {
            Node::Byte(byte) => self.emit(Instruction::Byte(*byte))?,
            Node::Any => self.emit(Instruction::Any)?,
            Node::Class { set, negated } => self.emit(Instruction::Class { set: *set, negated: *negated })?,
            Node::LineStart => self.emit(Instruction::LineStart)?,
            Node::LineEnd => self.emit(Instruction::LineEnd)?,
            Node::WordEdge { inside } => self.emit(Instruction::WordEdge { inside: *inside })?,
            Node::Repeated(group) => self.emit(Instruction::Repeated(*group))?,
            Node::Look { body, negated, behind } => {
                let look = self.emit(Instruction::LookEnd)?;
                self.node(*body)?;
                let end = self.emit(Instruction::LookEnd)? + 1;
                self.out[look] = Instruction::Look { negated: *negated, behind: *behind, end };
                look
            }
            Node::Sequence(parts) => return parts.iter().try_for_each(|&part| self.node(part)),
            Node::Either(first, second) => {
                let split = self.emit(Instruction::Match)?;
                self.node(*first)?;
                let jump = self.emit(Instruction::Match)?;
                self.out[split] = Instruction::Split { first: split + 1, second: jump + 1 };
                self.node(*second)?;
                self.out[jump] = Instruction::Jump(self.out.len());
                jump
            }
            Node::Repeat { body, kind: Repeat::Some, lazy } => {
                let start = self.out.len();
                self.node(*body)?;
                let split = self.split(start, self.out.len() + 1, *lazy);
                self.emit(split)?
            }
            Node::Repeat { body, kind, lazy } => {
                let split = self.emit(Instruction::Match)?;
                self.node(*body)?;
                if matches!(kind, Repeat::Any) {
                    self.emit(Instruction::Jump(split))?;
                }
                self.out[split] = self.split(split + 1, self.out.len(), *lazy);
                split
            }
            Node::Group { body, slot: None } => return self.node(*body),
            Node::Group { body, slot: Some(slot) } => {
                self.emit(Instruction::Save(2 * slot))?;
                self.node(*body)?;
                self.emit(Instruction::Save(2 * slot + 1))?
            }
        };
        Some(())
    }
}
