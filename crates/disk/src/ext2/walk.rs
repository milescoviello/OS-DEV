use super::directory::{Name, entries, is_dots};
use super::unnamed::number_in;
use super::{Error, Inode, InodeNumber, LARGEST_BLOCK, Node, Result, Volume};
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
    pub(super) fn child(&self, directory: &Node, name: &[u8]) -> Result<Option<Node>> {
        if !directory.inode.is_directory() {
            return Err(Error::NotDirectory);
        }
        self.lookup(&directory.inode, name)?.map(|number| self.node(number)).transpose()
    }

    pub fn find(&self, path: &[u8]) -> Result<Node> {
        if let Some(number) = number_in(path) {
            return self.node(number);
        }
        self.find_from(InodeNumber::ROOT, path, 0)
    }

    fn find_from(&self, start: InodeNumber, path: &[u8], links: usize) -> Result<Node> {
        let start = if path.starts_with(b"/") { InodeNumber::ROOT } else { start };
        let mut node = self.node(start)?;
        for name in path.split(|&byte| byte == b'/').filter(|name| !name.is_empty()) {
            let child = self.child(&node, name)?.ok_or(Error::NotFound)?;
            node = if child.inode.is_symlink() {
                if links == MOST_LINKS {
                    return Err(Error::TooManyLinks);
                }
                self.find_from(node.number, &self.target(&child.inode)?, links + 1)?
            } else {
                child
            };
        }
        Ok(node)
    }

    fn place_from(&self, start: InodeNumber, path: &[u8]) -> Result<Place> {
        let split = path.iter().rposition(|&byte| byte == b'/').map_or(0, |slash| slash + 1);
        let (parent, name) = path.split_at(split);
        let name = Name::new(name)?;
        let directory = self.find_from(start, parent, 0)?;
        let existing = self.child(&directory, name.bytes())?;
        Ok(Place { directory: directory.number, name, existing })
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

    pub fn find_link(&self, path: &[u8]) -> Result<Node> {
        self.place(path)?
            .into_existing()
            .and_then(|node| if node.inode.is_symlink() { Ok(node) } else { Err(Error::NotSymlink) })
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
        let mut at = self.node(directory)?;
        for _ in 0..self.inodes_per_group {
            if at.number == ancestor {
                return Ok(true);
            }
            if at.number == InodeNumber::ROOT {
                return Ok(false);
            }
            at = self.child(&at, Name::PARENT)?.ok_or(Error::Damaged)?;
        }
        Err(Error::Damaged)
    }
}
