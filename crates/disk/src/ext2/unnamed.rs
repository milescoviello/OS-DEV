use core::num::NonZero;

use super::{Error, Inode, InodeNumber, Node, Result, SUPERBLOCK, Time, Volume};
use crate::{Disk, put_u32, u32_at};

const FIRST_UNNAMED: usize = 232;
const PREFIX: &[u8] = b"\x01inode:";
const MOST: usize = 4096;

/// Asked with the number of the volume and that of an inode.
pub type IsOpen = fn(u32, u32) -> bool;

/// Leads to an inode wherever its name is by now. No other path starts with this byte.
pub fn path_of(number: InodeNumber) -> alloc::vec::Vec<u8> {
    [PREFIX, alloc::format!("{}", number.get()).as_bytes()].concat()
}

pub(super) fn number_in(path: &[u8]) -> Option<InodeNumber> {
    let digits = path.strip_prefix(b"/").unwrap_or(path).strip_prefix(PREFIX)?;
    InodeNumber::new(core::str::from_utf8(digits).ok()?.parse().ok()?)
}

/// A file that has lost its last name stays while a program has it open. Until then it is in a list on the disk, so that
/// whoever mounts the volume after a crash can give its blocks back. The list goes through the time of deletion.
impl<D: Disk> Volume<D> {
    pub fn keep_open_files(mut self, number: u32, is_open: IsOpen) -> Self {
        (self.number, self.is_open) = (number, is_open);
        self
    }

    fn first_unnamed(&self) -> Result<Option<InodeNumber>> {
        let superblock = self.read_sector(self.start + SUPERBLOCK)?;
        Ok(InodeNumber::new(u32_at(&superblock, FIRST_UNNAMED)))
    }

    fn set_first_unnamed(&self, number: u32) -> Result<()> {
        let at = self.start + SUPERBLOCK;
        let mut superblock = self.read_sector(at)?;
        put_u32(&mut superblock, FIRST_UNNAMED, number);
        self.write_sectors(at, &superblock)
    }

    pub(super) fn keep_unnamed(&self, number: InodeNumber, inode: &mut Inode) -> Result<()> {
        inode.set_time_deleted(self.first_unnamed()?.map_or(0, InodeNumber::get));
        self.write_inode(number, inode)?;
        self.set_first_unnamed(number.get())
    }

    fn unnamed(&self) -> impl Iterator<Item = Result<Node>> {
        let mut next = self.first_unnamed().transpose();
        core::iter::from_fn(move || {
            let node = next.take()?.and_then(|number| self.node(number));
            next = node.as_ref().ok().and_then(|node| InodeNumber::new(node.inode.time_deleted())).map(Ok);
            Some(node)
        })
        .take(MOST)
    }

    pub fn delete_unnamed(&self, number: u32, now: Time) -> Result<()> {
        let mut before: Option<Node> = None;
        for node in self.unnamed() {
            let mut node = node?;
            if node.number.get() != number {
                before = Some(node);
                continue;
            }
            let next = node.inode.time_deleted();
            match before {
                None => self.set_first_unnamed(next)?,
                Some(Node { number, mut inode }) => {
                    inode.set_time_deleted(next);
                    self.write_inode(number, &inode)?;
                }
            }
            return self.delete_inode(node.number, &mut node.inode, now);
        }
        Err(Error::NotFound)
    }

    /// What was open when the machine stopped.
    pub fn delete_all_unnamed(&self, now: Time) -> Result<usize> {
        let mut count = 0;
        while let Some(number) = self.first_unnamed()?.filter(|_| count < MOST) {
            let mut node = self.node(number)?;
            if node.inode.links() != 0 {
                return Err(Error::Damaged);
            }
            self.set_first_unnamed(node.inode.time_deleted())?;
            self.delete_inode(number, &mut node.inode, now)?;
            count += 1;
        }
        Ok(count)
    }
}

const _: () = assert!(FIRST_UNNAMED + size_of::<NonZero<u32>>() <= crate::SECTOR);
