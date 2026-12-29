use super::directory::{Name, entries, is_dots};
use super::unnamed::number_in;
use super::{Child, Error, Inode, InodeNumber, Kind, LARGEST_BLOCK, NameIn, Node, Result, Volume};
use crate::Disk;

const MOST_LINKS: usize = 8;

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
        // A new directory gets these without a change of a name.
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
        self.find_steadily(|| self.node(self.find_from(InodeNumber::ROOT, path, 0)?))
    }

    fn find_from(&self, start: InodeNumber, path: &[u8], links: usize) -> Result<InodeNumber> {
        let start = if path.starts_with(b"/") { InodeNumber::ROOT } else { start };
        let mut at = Child { number: start, kind: Kind::Directory };
        for name in path.split(|&byte| byte == b'/').filter(|name| !name.is_empty()) {
            if at.kind != Kind::Directory {
                return Err(Error::NotDirectory);
            }
            let child = self.child(at.number, name)?.ok_or(Error::NotFound)?;
            at = if child.kind == Kind::Symlink {
                if links == MOST_LINKS {
                    return Err(Error::TooManyLinks);
                }
                let target = self.target(&self.read_inode(child.number)?)?;
                self.node(self.find_from(at.number, &target, links + 1)?)?.as_child()
            } else {
                child
            };
        }
        Ok(at.number)
    }

    fn place_from(&self, start: InodeNumber, path: &[u8]) -> Result<Place> {
        let split = path.iter().rposition(|&byte| byte == b'/').map_or(0, |slash| slash + 1);
        let (parent, name) = path.split_at(split);
        let name = Name::new(name)?;
        let directory = self.find_from(start, parent, 0)?;
        let existing = self.child(directory, name.bytes())?.map(|child| self.node(child.number)).transpose()?;
        Ok(Place { directory, name, existing })
    }

    pub(super) fn place(&self, path: &[u8]) -> Result<Place> {
        self.place_from(InodeNumber::ROOT, path)
    }

    pub(super) fn place_to_write(&self, path: &[u8]) -> Result<Place> {
        if let Some(number) = number_in(path) {
            let name = Name::new(b".")?;
            return Ok(Place { directory: InodeNumber::ROOT, name, existing: Some(self.node(number)?) });
        }
        let mut place = self.place(path)?;
        for _ in 0..=MOST_LINKS {
            let Some(link) = place.existing.take_if(|node| node.inode.is_symlink()) else {
                return if place.existing.as_ref().is_some_and(|node| node.inode.is_directory()) {
                    Err(Error::IsDirectory)
                } else {
                    Ok(place)
                };
            };
            place = self.place_from(place.directory, &self.target(&link.inode)?)?;
        }
        Err(Error::TooManyLinks)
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
