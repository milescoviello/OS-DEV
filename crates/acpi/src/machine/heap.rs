use alloc::vec::Vec;

use super::Error;
use crate::namespace::Name;

pub type Id = u32;

/// Strings, buffers and packages are shared: a method changes the package that it was given, not a copy of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Value {
    #[default]
    None,
    Integer(u64),
    Text(Id),
    Buffer(Id),
    Package(Id),
    /// A name in a package, which can mean something that is only defined later.
    Name(Id),
    Node(usize),
    Reference(Target),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Node(usize),
    Variable { frame: usize, slot: usize },
    Element(Id, usize),
}

#[derive(Clone, Debug)]
pub enum Content {
    Bytes(Vec<u8>),
    Values(Vec<Value>),
    Path { scope: usize, path: Path },
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Path {
    pub is_from_root: bool,
    pub ups: usize,
    names: [Name; Self::MOST],
    count: usize,
}

impl Path {
    const MOST: usize = 12;

    pub fn push(&mut self, name: Name) -> Option<()> {
        *self.names.get_mut(self.count)? = name;
        self.count += 1;
        Some(())
    }

    pub fn names(&self) -> &[Name] {
        &self.names[..self.count]
    }

    pub fn is_searched(&self) -> bool {
        self.count == 1 && self.ups == 0 && !self.is_from_root
    }

    /// Names in text can be shorter than four letters.
    pub fn parse(text: &str) -> Option<Self> {
        let mut path = Self::default();
        let rest = text.strip_prefix('\\');
        path.is_from_root = rest.is_some();
        let rest = rest.unwrap_or(text);
        path.ups = rest.bytes().take_while(|&byte| byte == b'^').count();
        for part in rest[path.ups..].split('.').filter(|part| !part.is_empty()) {
            let mut name = *b"____";
            name.get_mut(..part.len())?.copy_from_slice(part.as_bytes());
            path.push(name)?;
        }
        Some(path)
    }
}

#[derive(Default)]
pub struct Heap {
    contents: Vec<Option<Content>>,
    free: Vec<Id>,
}

impl Heap {
    pub fn add(&mut self, content: Content) -> Result<Id, Error> {
        if let Some(id) = self.free.pop() {
            self.contents[id as usize] = Some(content);
            return Ok(id);
        }
        self.contents.try_reserve(1).map_err(|_| Error::NoMemory)?;
        self.contents.push(Some(content));
        Ok(self.contents.len() as Id - 1)
    }

    pub fn bytes_of(&mut self, bytes: &[u8]) -> Result<Id, Error> {
        let mut copy = Vec::new();
        copy.try_reserve_exact(bytes.len()).map_err(|_| Error::NoMemory)?;
        copy.extend_from_slice(bytes);
        self.add(Content::Bytes(copy))
    }

    pub fn bytes(&self, id: Id) -> &[u8] {
        match self.contents.get(id as usize) {
            Some(Some(Content::Bytes(bytes))) => bytes,
            _ => &[],
        }
    }

    pub fn bytes_mut(&mut self, id: Id) -> &mut [u8] {
        match self.contents.get_mut(id as usize) {
            Some(Some(Content::Bytes(bytes))) => bytes,
            _ => &mut [],
        }
    }

    pub fn values(&self, id: Id) -> &[Value] {
        match self.contents.get(id as usize) {
            Some(Some(Content::Values(values))) => values,
            _ => &[],
        }
    }

    pub fn values_mut(&mut self, id: Id) -> &mut [Value] {
        match self.contents.get_mut(id as usize) {
            Some(Some(Content::Values(values))) => values,
            _ => &mut [],
        }
    }

    pub fn path(&self, id: Id) -> Option<(usize, Path)> {
        match self.contents.get(id as usize) {
            Some(Some(Content::Path { scope, path })) => Some((*scope, *path)),
            _ => None,
        }
    }

    pub fn len(&self, id: Id) -> usize {
        self.bytes(id).len().max(self.values(id).len())
    }

    pub fn copy(&mut self, value: Value, depth: usize) -> Result<Value, Error> {
        if depth == 0 {
            return Err(Error::TooDeep);
        }
        Ok(match value {
            Value::Text(id) => Value::Text(self.copy_bytes(id)?),
            Value::Buffer(id) => Value::Buffer(self.copy_bytes(id)?),
            Value::Package(id) => {
                let mut values = Vec::new();
                values.try_reserve_exact(self.values(id).len()).map_err(|_| Error::NoMemory)?;
                values.extend_from_slice(self.values(id));
                for value in &mut values {
                    *value = self.copy(*value, depth - 1)?;
                }
                Value::Package(self.add(Content::Values(values))?)
            }
            other => other,
        })
    }

    fn copy_bytes(&mut self, id: Id) -> Result<Id, Error> {
        let mut copy = Vec::new();
        copy.try_reserve_exact(self.bytes(id).len()).map_err(|_| Error::NoMemory)?;
        copy.extend_from_slice(self.bytes(id));
        self.add(Content::Bytes(copy))
    }

    pub fn keep_only(&mut self, roots: impl Iterator<Item = Value>) {
        let mut is_kept = Vec::new();
        if is_kept.try_reserve_exact(self.contents.len()).is_err() {
            return;
        }
        is_kept.resize(self.contents.len(), false);
        for root in roots {
            self.mark(root, &mut is_kept);
        }
        for (id, content) in self.contents.iter_mut().enumerate() {
            if content.is_some() && !is_kept[id] && self.free.try_reserve(1).is_ok() {
                *content = None;
                self.free.push(id as Id);
            }
        }
    }

    fn mark(&self, value: Value, is_kept: &mut [bool]) {
        let id = match value {
            Value::Text(id) | Value::Buffer(id) | Value::Package(id) | Value::Name(id) => id,
            Value::Reference(Target::Element(id, _)) => id,
            _ => return,
        };
        if let Some(mark) = is_kept.get_mut(id as usize).filter(|mark| !**mark) {
            *mark = true;
            self.values(id).iter().for_each(|&value| self.mark(value, is_kept));
        }
    }
}
