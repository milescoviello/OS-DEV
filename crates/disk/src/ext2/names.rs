use super::directory::{DIRECTORY_ENTRY, FILE_ENTRY, Name, PIPE_ENTRY, SOCKET_ENTRY, SYMLINK_ENTRY};
use super::inode::{DIRECTORY, MAP_LEN, PIPE, SOCKET, SYMLINK};
use super::walk::Place;
use super::{Error, Inode, InodeNumber, LARGEST_BLOCK, Node, Result, Volume};
use crate::Disk;

const NEW_DIRECTORY: u16 = DIRECTORY | 0o755;
const NEW_SYMLINK: u16 = SYMLINK | 0o777;
const NEW_SOCKET: u16 = SOCKET | 0o755;
const NEW_PIPE: u16 = PIPE | 0o644;

fn kind_of(node: &Node) -> u8 {
    match &node.inode {
        inode if inode.is_directory() => DIRECTORY_ENTRY,
        inode if inode.is_symlink() => SYMLINK_ENTRY,
        inode if inode.is_socket() => SOCKET_ENTRY,
        inode if inode.is_pipe() => PIPE_ENTRY,
        _ => FILE_ENTRY,
    }
}

impl<D: Disk> Volume<D> {
    fn change_links(&self, number: InodeNumber, change: i16) -> Result<()> {
        let mut inode = self.read_inode(number)?;
        inode.set_links(inode.links().wrapping_add_signed(change));
        self.write_inode(number, &inode)
    }

    /// The name comes last, so an interrupted change leaves nothing that a path can reach.
    pub(super) fn create(
        &self,
        place: &Place,
        mut inode: Inode,
        kind: u8,
        now: u32,
        fill: impl FnOnce(&mut Inode, InodeNumber) -> Result<()>,
    ) -> Result<InodeNumber> {
        let number = self.allocate_inode()?;
        let result = fill(&mut inode, number)
            .and_then(|()| self.write_inode(number, &inode))
            .and_then(|()| self.add_name(place.directory, &place.name, number, kind));
        if result.is_err() {
            _ = self.delete_inode(number, &mut inode, now);
        }
        result.map(|()| number)
    }

    pub fn make_directory(&self, path: &[u8], now: u32) -> Result<()> {
        let place = self.place(path)?.require_free()?;
        let mut inode = Inode::new(NEW_DIRECTORY, now);
        inode.set_links(2);
        inode.set_size(self.block_size as u32);
        let number = self.create(&place, inode, DIRECTORY_ENTRY, now, |inode, number| {
            let block = self.block_for(inode, 0)?.block;
            self.write_block(block, &self.empty_directory(number, place.directory))
        })?;
        self.change_links(place.directory, 1)?;
        self.count_directory(number, 1)
    }

    pub fn make_symlink(&self, path: &[u8], target: &[u8], now: u32) -> Result<()> {
        if !(1..self.block_size).contains(&target.len()) {
            return Err(Error::Unsupported);
        }
        let place = self.place(path)?.require_free()?;
        let mut inode = Inode::new(NEW_SYMLINK, now);
        inode.set_size(target.len() as u32);
        let fill = |inode: &mut Inode, _| {
            // One byte stays free, as in Linux, or `e2fsck` calls the link damaged.
            if target.len() < MAP_LEN {
                inode.map_mut()[..target.len()].copy_from_slice(target);
                return Ok(());
            }
            let mut content = [0; LARGEST_BLOCK];
            content[..target.len()].copy_from_slice(target);
            let block = self.block_for(inode, 0)?.block;
            self.write_block(block, &content)
        };
        self.create(&place, inode, SYMLINK_ENTRY, now, fill).map(|_| ())
    }

    pub fn make_socket(&self, path: &[u8], now: u32) -> Result<()> {
        let place = self.place(path)?.require_free()?;
        self.create(&place, Inode::new(NEW_SOCKET, now), SOCKET_ENTRY, now, |_, _| Ok(())).map(|_| ())
    }

    pub fn make_pipe(&self, path: &[u8], now: u32) -> Result<()> {
        let place = self.place(path)?.require_free()?;
        self.create(&place, Inode::new(NEW_PIPE, now), PIPE_ENTRY, now, |_, _| Ok(())).map(|_| ())
    }

    pub fn link(&self, path: &[u8], new_path: &[u8], now: u32) -> Result<()> {
        let mut node = self.find(path)?;
        if node.inode.is_directory() {
            return Err(Error::IsDirectory);
        }
        let place = self.place(new_path)?.require_free()?;
        self.add_name(place.directory, &place.name, node.number, kind_of(&node))?;
        node.inode.set_links(node.inode.links().wrapping_add(1));
        node.inode.stamp(now);
        self.write_inode(node.number, &node.inode)
    }

    fn drop_link(&self, node: Node, now: u32) -> Result<()> {
        let Node { number, mut inode, .. } = node;
        if inode.links() <= 1 && !(self.is_open)(self.number, number.get()) {
            return self.delete_inode(number, &mut inode, now);
        }
        if inode.links() <= 1 {
            inode.set_links(0);
            inode.stamp(now);
            return self.keep_unnamed(number, &mut inode);
        }
        inode.set_links(inode.links() - 1);
        inode.stamp(now);
        self.write_inode(number, &inode)
    }

    pub fn remove(&self, path: &[u8], now: u32) -> Result<()> {
        let mut place = self.place(path)?.require_ordinary_name()?;
        let mut node = place.existing.take().ok_or(Error::NotFound)?;
        if node.inode.is_directory() && !self.is_empty(&node.inode)? {
            return Err(Error::NotEmpty);
        }
        self.remove_name(place.directory, place.name.bytes())?;
        if !node.inode.is_directory() {
            return self.drop_link(node, now);
        }
        self.delete_inode(node.number, &mut node.inode, now)?;
        self.change_links(place.directory, -1)?;
        self.count_directory(node.number, -1)
    }

    pub fn rename(&self, path: &[u8], new_path: &[u8], replaces: bool, now: u32) -> Result<()> {
        let mut old = self.place(path)?.require_ordinary_name()?;
        let mut new = self.place(new_path)?.require_ordinary_name()?;
        let mut node = old.existing.take().ok_or(Error::NotFound)?;
        if node.inode.is_directory() && self.is_below(new.directory, node.number)? {
            return Err(Error::BadName);
        }
        if let Some(target) = new.existing.take() {
            if !replaces {
                return Err(Error::Exists);
            }
            if target.number == node.number {
                return Ok(());
            }
            if target.inode.is_directory() || node.inode.is_directory() {
                return Err(Error::IsDirectory);
            }
            self.remove_name(new.directory, new.name.bytes())?;
            self.drop_link(target, now)?;
        }
        self.add_name(new.directory, &new.name, node.number, kind_of(&node))?;
        self.remove_name(old.directory, old.name.bytes())
            .inspect_err(|_| _ = self.remove_name(new.directory, new.name.bytes()))?;
        if node.inode.is_directory() && old.directory != new.directory {
            self.change_name(node.number, Name::PARENT, new.directory, DIRECTORY_ENTRY)?;
            self.change_links(old.directory, -1)?;
            self.change_links(new.directory, 1)?;
        }
        node.inode.stamp(now);
        self.write_inode(node.number, &node.inode)
    }

    pub fn exchange(&self, path: &[u8], other_path: &[u8], now: u32) -> Result<()> {
        let [mut first, mut second] = [self.place(path)?, self.place(other_path)?];
        let [Some(mut node), Some(mut other)] = [&mut first, &mut second].map(|place| place.existing.take()) else {
            return Err(Error::NotFound);
        };
        if node.number == other.number {
            return Ok(());
        }
        if (node.inode.is_directory() || other.inode.is_directory()) && first.directory != second.directory {
            return Err(Error::Unsupported);
        }
        self.change_name(first.directory, first.name.bytes(), other.number, kind_of(&other))?;
        self.change_name(second.directory, second.name.bytes(), node.number, kind_of(&node))
            .inspect_err(|_| _ = self.change_name(first.directory, first.name.bytes(), node.number, kind_of(&node)))?;
        for node in [&mut node, &mut other] {
            node.inode.stamp(now);
            self.write_inode(node.number, &node.inode)?;
        }
        Ok(())
    }
}
