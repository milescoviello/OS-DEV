use alloc::vec::Vec;

use super::directory::{Name, entries, is_dots};
use super::unnamed::number_in;
use super::{Child, Error, Inode, InodeNumber, Kind, LARGEST_BLOCK, NameIn, Node, Result, Volume};
use crate::Disk;

const ROOT: Child = Child { number: InodeNumber::ROOT, kind: Kind::Directory };

pub struct WayOut {
    pub end: usize,
    pub target: Option<Vec<u8>>,
}

pub(super) struct Place {
    pub(super) directory: InodeNumber,
    pub(super) name: Name,
    pub(super) existing: Option<Node>,
}

impl Place {
    pub(super) fn into_existing(self) -> Result<Node> {
        self.existing.ok_or(Error::NotFound)
    }

    pub(super) fn require_free(self) -> Result<Self> {
        if self.existing.is_some() { Err(Error::Exists) } else { Ok(self) }
    }

    pub(super) fn require_ordinary_name(self) -> Result<Self> {
        if self.name.is_dots() { Err(Error::BadName) } else { Ok(self) }
    }
}

impl<D: Disk> Volume<D> {
    fn child(&self, directory: InodeNumber, name: &[u8]) -> Result<Option<Child>> {
        let place = NameIn { volume: self.number, directory, name };
        if let Some(known) = self.known.get(place) {
            return Ok(known);
        }
        let version = self.names_version();
        let inode = self.read_inode(directory)?;
        if !inode.is_directory() {
            return Err(Error::NotDirectory);
        }
        let node = self.lookup(&inode, name)?.map(|number| self.node(number)).transpose()?;
        let child = node.map(|node| node.as_child());
        if !is_dots(name) {
            self.known.keep(place, child, &|| self.names_version() == version);
        }
        Ok(child)
    }

    /// When a name changes in the meantime, the inode can belong to another file by then.
    fn find_steadily(&self, find: impl Fn() -> Result<Node>) -> Result<Node> {
        loop {
            let version = self.names_version();
            let found = find();
            if self.names_version() == version {
                return found;
            }
        }
    }

    pub fn find(&self, path: &[u8]) -> Result<Node> {
        if let Some(number) = number_in(path) {
            return self.node(number);
        }
        self.find_steadily(|| match self.walk(path)? {
            Child { kind: Kind::Symlink, .. } => Err(Error::LeadsAway),
            found => self.node(found.number),
        })
    }

    fn step(&self, at: Child, name: &[u8]) -> Result<Child> {
        match at.kind {
            Kind::Symlink => Err(Error::LeadsAway),
            Kind::Directory if at.number == InodeNumber::ROOT && name == b".." => Err(Error::LeadsAway),
            Kind::Directory => self.child(at.number, name)?.ok_or(Error::NotFound),
            _ => Err(Error::NotDirectory),
        }
    }

    fn walk(&self, path: &[u8]) -> Result<Child> {
        let mut names = path.split(|&byte| byte == b'/').filter(|name| !name.is_empty());
        names.try_fold(ROOT, |at, name| self.step(at, name))
    }

    /// Links are for the caller to follow, because only it knows what else is mounted.
    pub fn way_out(&self, path: &[u8]) -> Result<Option<WayOut>> {
        let (mut at, mut end) = (ROOT, 0);
        for name in path.split(|&byte| byte == b'/') {
            end += name.len();
            if !name.is_empty() {
                at = match self.step(at, name) {
                    Err(Error::LeadsAway) => return Ok(Some(WayOut { end, target: None })),
                    child => child?,
                };
            }
            if at.kind == Kind::Symlink {
                let target = Some(self.target(&self.read_inode(at.number)?)?);
                return Ok(Some(WayOut { end, target }));
            }
            end += 1;
        }
        Ok(None)
    }

    pub(super) fn place(&self, path: &[u8]) -> Result<Place> {
        let split = path.iter().rposition(|&byte| byte == b'/').map_or(0, |slash| slash + 1);
        let (parent, name) = path.split_at(split);
        let name = Name::new(name)?;
        let parent = self.walk(parent)?;
        if parent.kind == Kind::Symlink {
            return Err(Error::LeadsAway);
        }
        let directory = parent.number;
        let existing = self.child(directory, name.bytes())?.map(|child| self.node(child.number)).transpose()?;
        Ok(Place { directory, name, existing })
    }

    pub(super) fn place_to_write(&self, path: &[u8]) -> Result<Place> {
        let place = match number_in(path) {
            Some(number) => {
                let name = Name::new(b".")?;
                Place { directory: InodeNumber::ROOT, name, existing: Some(self.node(number)?) }
            }
            None => self.place(path)?,
        };
        match &place.existing {
            Some(node) if node.inode.is_symlink() => Err(Error::LeadsAway),
            Some(node) => node.inode.check_is_file().map(|()| place),
            None => Ok(place),
        }
    }

    pub fn find_without_following(&self, path: &[u8]) -> Result<Node> {
        if path.is_empty() || path.ends_with(b"/") || number_in(path).is_some() {
            return self.find(path);
        }
        self.find_steadily(|| self.place(path)?.into_existing())
    }

    pub fn find_link(&self, path: &[u8]) -> Result<Node> {
        let node = self.find_steadily(|| self.place(path)?.into_existing())?;
        if node.inode.is_symlink() { Ok(node) } else { Err(Error::NotSymlink) }
    }

    pub fn list(&self, directory: &Node, mut wants_more: impl FnMut(&[u8], &Node) -> bool) -> Result<()> {
        if !directory.inode.is_directory() {
            return Err(Error::NotDirectory);
        }
        let stopped = self.search(&directory.inode, &mut [0; LARGEST_BLOCK], |_, content| {
            for entry in entries(content) {
                let entry = entry?;
                let Some(number) = entry.inode.filter(|_| !entry.name.is_empty() && !is_dots(entry.name)) else {
                    continue;
                };
                if !wants_more(entry.name, &self.node(number)?) {
                    return Ok(Some(()));
                }
            }
            Ok(None)
        });
        stopped.map(|_| ())
    }

    pub(super) fn is_empty(&self, directory: &Inode) -> Result<bool> {
        let found = self.search(directory, &mut [0; LARGEST_BLOCK], |_, content| {
            for entry in entries(content) {
                let entry = entry?;
                if entry.inode.is_some() && !entry.name.is_empty() && !is_dots(entry.name) {
                    return Ok(Some(()));
                }
            }
            Ok(None)
        })?;
        Ok(found.is_none())
    }

    pub(super) fn is_below(&self, directory: InodeNumber, ancestor: InodeNumber) -> Result<bool> {
        let mut at = directory;
        for _ in 0..self.inodes_per_group {
            if at == ancestor {
                return Ok(true);
            }
            if at == InodeNumber::ROOT {
                return Ok(false);
            }
            at = self.child(at, Name::PARENT)?.ok_or(Error::Damaged)?.number;
        }
        Err(Error::Damaged)
    }
}
