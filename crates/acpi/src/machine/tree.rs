use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use super::Error;
use super::heap::{Id, Path, Value};
use crate::code::Code;
use crate::namespace::{Kind, Name};

pub const ROOT: usize = 0;

#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub space: u8,
    pub start: u64,
    pub len: u64,
}

#[derive(Clone, Copy, Debug)]
pub enum FieldPlace {
    Region(usize),
    Behind { index: usize, data: usize },
    InBank { region: usize, bank: usize, value: u64 },
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub place: FieldPlace,
    pub at: usize,
    pub bits: usize,
    pub flags: u8,
}

#[derive(Clone, Copy, Debug)]
pub enum What<'a> {
    Place(Kind),
    Value(Value),
    Method {
        code: Code<'a>,
        arguments: usize,
    },
    Region(Region),
    Field(Field),
    PartOfBuffer {
        buffer: Id,
        at: usize,
        bits: usize,
    },
    Alias(usize),
    /// `_OSI`, which the system answers. Firmware looks whether it is there before it asks.
    KnowsSystem,
}

pub struct Node<'a> {
    pub name: Name,
    pub parent: usize,
    pub what: What<'a>,
}

pub struct Tree<'a> {
    nodes: Vec<Node<'a>>,
    children: BTreeMap<(usize, Name), usize>,
    free: Vec<usize>,
}

impl<'a> Tree<'a> {
    pub fn new() -> Self {
        let root = Node { name: *b"\\___", parent: ROOT, what: What::Place(Kind::Scope) };
        let mut tree = Self { nodes: Vec::from([root]), children: BTreeMap::new(), free: Vec::new() };
        for name in [*b"_GPE", *b"_PR_", *b"_SB_", *b"_SI_", *b"_TZ_"] {
            _ = tree.add(ROOT, name, What::Place(Kind::Scope));
        }
        tree
    }

    pub fn node(&self, node: usize) -> &Node<'a> {
        &self.nodes[node]
    }

    pub fn set(&mut self, node: usize, what: What<'a>) {
        self.nodes[node].what = what;
    }

    pub fn add(&mut self, parent: usize, name: Name, what: What<'a>) -> Result<usize, Error> {
        if let Some(&known) = self.children.get(&(parent, name)) {
            self.nodes[known].what = what;
            return Ok(known);
        }
        let node = Node { name, parent, what };
        let place = if let Some(place) = self.free.pop() {
            self.nodes[place] = node;
            place
        } else {
            self.nodes.try_reserve(1).map_err(|_| Error::NoMemory)?;
            self.nodes.push(node);
            self.nodes.len() - 1
        };
        self.children.insert((parent, name), place);
        Ok(place)
    }

    pub fn remove(&mut self, node: usize) {
        let Node { name, parent, .. } = self.nodes[node];
        if self.children.remove(&(parent, name)).is_some() {
            self.nodes[node].what = What::Value(Value::None);
            self.free.push(node);
        }
    }

    pub fn child(&self, parent: usize, name: Name) -> Option<usize> {
        let mut node = *self.children.get(&(parent, name))?;
        while let What::Alias(other) = self.nodes[node].what {
            node = other;
        }
        Some(node)
    }

    pub fn children(&self, parent: usize) -> impl Iterator<Item = usize> {
        self.children.range((parent, [0; 4])..=(parent, [0xFF; 4])).map(|(_, &node)| node)
    }

    fn start(&self, scope: usize, path: &Path) -> usize {
        let start = if path.is_from_root { ROOT } else { scope };
        (0..path.ups).fold(start, |node, _| self.nodes[node].parent)
    }

    /// A name alone is also looked for in the scopes around it.
    pub fn find(&self, scope: usize, path: &Path) -> Option<usize> {
        if let ([name], true) = (path.names(), path.is_searched()) {
            let mut scope = scope;
            loop {
                match self.child(scope, *name) {
                    None if scope != ROOT => scope = self.nodes[scope].parent,
                    found => return found,
                }
            }
        }
        path.names().iter().try_fold(self.start(scope, path), |node, &name| self.child(node, name))
    }

    pub fn define(&mut self, scope: usize, path: &Path, what: What<'a>) -> Result<usize, Error> {
        let Some((&name, above)) = path.names().split_last() else { return Ok(self.start(scope, path)) };
        let parent = above.iter().try_fold(self.start(scope, path), |node, &name| self.child(node, name));
        self.add(parent.ok_or(Error::NoObject(name))?, name, what)
    }

    pub fn path_of(&self, node: usize) -> String {
        let mut path = String::new();
        self.write_path(node, &mut path);
        path
    }

    fn write_path(&self, node: usize, path: &mut String) {
        if node == ROOT {
            return path.push('\\');
        }
        let Node { name, parent, .. } = self.nodes[node];
        self.write_path(parent, path);
        if parent != ROOT {
            path.push('.');
        }
        path.extend(name.iter().map(|&byte| char::from(byte)));
    }

    pub fn values(&self) -> impl Iterator<Item = Value> {
        self.nodes.iter().filter_map(|node| match node.what {
            What::Value(value) => Some(value),
            What::PartOfBuffer { buffer, .. } => Some(Value::Buffer(buffer)),
            _ => None,
        })
    }

    pub fn of_kind(&self, kind: Kind) -> impl Iterator<Item = usize> {
        self.children
            .values()
            .copied()
            .filter(move |&node| matches!(self.nodes[node].what, What::Place(own) if own == kind))
    }
}
