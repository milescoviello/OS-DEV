use core::sync::atomic::Ordering::*;

use super::map::Mapped;
use super::{Block, BlockNumber, Error, Inode, InodeNumber, LARGEST_BLOCK, NameIn, Result, Volume};
use crate::{Disk, put_u16, put_u32, u16_at, u32_at};

const HEADER: usize = 8;
const LONGEST_NAME: usize = 255;

pub(super) const FILE_ENTRY: u8 = 1;
pub(super) const DIRECTORY_ENTRY: u8 = 2;
pub(super) const DEVICE_ENTRY: u8 = 3;
pub(super) const DISK_ENTRY: u8 = 4;
pub(super) const PIPE_ENTRY: u8 = 5;
pub(super) const SOCKET_ENTRY: u8 = 6;
pub(super) const SYMLINK_ENTRY: u8 = 7;

#[derive(Clone)]
pub(super) struct Name {
    bytes: [u8; LONGEST_NAME],
    len: u8,
}

impl Name {
    pub(super) const PARENT: &[u8] = b"..";

    pub(super) fn new(name: &[u8]) -> Result<Self> {
        let mut bytes = [0; LONGEST_NAME];
        bytes.get_mut(..name.len()).filter(|to| !to.is_empty()).ok_or(Error::BadName)?.copy_from_slice(name);
        Ok(Self { bytes, len: name.len() as u8 })
    }

    pub(super) fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len.into()]
    }

    pub(super) fn is_dots(&self) -> bool {
        is_dots(self.bytes())
    }
}

pub(super) fn is_dots(name: &[u8]) -> bool {
    matches!(name, b"." | b"..")
}

pub(super) struct Entry<'a> {
    at: usize,
    space: usize,
    pub(super) inode: Option<InodeNumber>,
    pub(super) name: &'a [u8],
}

impl Entry<'_> {
    fn is(&self, name: &[u8]) -> bool {
        self.inode.is_some() && self.name == name
    }

    fn used(&self) -> usize {
        if self.inode.is_some() { size_with(self.name) } else { 0 }
    }
}

fn size_with(name: &[u8]) -> usize {
    HEADER + name.len().next_multiple_of(4)
}

fn entry_at(content: &[u8], at: usize) -> Result<Entry<'_>> {
    let entry = content.get(at..at + HEADER).ok_or(Error::Damaged)?;
    let (space, len) = (usize::from(u16_at(entry, 4)), usize::from(entry[6]));
    let name = content.get(at + HEADER..at + HEADER + len).filter(|_| space >= HEADER + len);
    if space % 4 != 0 || at + space > content.len() {
        return Err(Error::Damaged);
    }
    Ok(Entry { at, space, inode: InodeNumber::new(u32_at(entry, 0)), name: name.ok_or(Error::Damaged)? })
}

pub(super) fn entries(content: &[u8]) -> impl Iterator<Item = Result<Entry<'_>>> {
    let mut next = Some(0);
    core::iter::from_fn(move || {
        let entry = entry_at(content, next.filter(|&at| at < content.len())?);
        next = entry.as_ref().ok().map(|entry| entry.at + entry.space);
        Some(entry)
    })
}

fn find_entry<'a>(content: &'a [u8], wanted: impl Fn(&Entry) -> bool) -> Result<Option<Entry<'a>>> {
    entries(content).find(|entry| entry.as_ref().map_or(true, &wanted)).transpose()
}

fn put_entry(content: &mut [u8], (at, space): (usize, usize), number: InodeNumber, kind: u8, name: &[u8]) {
    let entry = &mut content[at..at + space];
    put_u32(entry, 0, number.get());
    put_u16(entry, 4, space as u16);
    entry[6] = name.len() as u8;
    entry[7] = kind;
    entry[HEADER..HEADER + name.len()].copy_from_slice(name);
}

impl<D: Disk> Volume<D> {
    fn shown_kind(&self, kind: u8) -> u8 {
        if self.features.entries_have_kinds { kind } else { 0 }
    }

    pub(super) fn empty_directory(&self, number: InodeNumber, parent: InodeNumber) -> Block {
        let mut content = [0; LARGEST_BLOCK];
        let (first, kind) = (size_with(b"."), self.shown_kind(DIRECTORY_ENTRY));
        put_entry(&mut content, (0, first), number, kind, b".");
        put_entry(&mut content, (first, self.block_size - first), parent, kind, Name::PARENT);
        content
    }

    pub(super) fn search<T>(
        &self,
        directory: &Inode,
        content: &mut Block,
        mut wanted: impl FnMut(BlockNumber, &mut [u8]) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        for index in 0..directory.size().div_ceil(self.block_size as u64) as u32 {
            let Some(block) = self.block_of(directory, index)? else { continue };
            self.read_block(block, content)?;
            if let Some(found) = wanted(block, &mut content[..self.block_size])? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    pub(super) fn lookup(&self, directory: &Inode, name: &[u8]) -> Result<Option<InodeNumber>> {
        self.search(directory, &mut [0; LARGEST_BLOCK], |_, content| {
            Ok(find_entry(content, |entry| entry.is(name))?.and_then(|entry| entry.inode))
        })
    }

    fn name_has_changed(&self, directory: InodeNumber, name: &[u8]) {
        self.names_version.fetch_add(1, AcqRel);
        self.known.forget(NameIn { volume: self.number, directory, name });
    }

    fn change_name_in(
        &self,
        (number, directory): (InodeNumber, &Inode),
        name: &[u8],
        mut change: impl FnMut(&mut [u8]) -> Result<Option<()>>,
    ) -> Result<Option<()>> {
        let mut content = [0; LARGEST_BLOCK];
        let block = self.search(directory, &mut content, |block, content| Ok(change(content)?.map(|()| block)))?;
        let Some(block) = block else { return Ok(None) };
        let result = self.write_block(block, &content);
        self.name_has_changed(number, name);
        result.map(Some)
    }

    pub(super) fn add_name(&self, directory: InodeNumber, name: &Name, number: InodeNumber, kind: u8) -> Result<()> {
        let mut inode = self.read_inode(directory)?;
        let (name, kind) = (name.bytes(), self.shown_kind(kind));
        if inode.has_index() {
            inode.drop_index();
            self.write_inode(directory, &inode)?;
        }
        let added = self.change_name_in((directory, &inode), name, |content| {
            let has_room = |entry: &Entry| entry.space >= entry.used() + size_with(name);
            let Some(Entry { at, space, inode, name: before, .. }) = find_entry(content, has_room)? else {
                return Ok(None);
            };
            let used = if inode.is_some() { size_with(before) } else { 0 };
            if used != 0 {
                put_u16(content, at + 4, used as u16);
            }
            put_entry(content, (at + used, space - used), number, kind, name);
            Ok(Some(()))
        })?;
        if added.is_some() {
            return Ok(());
        }
        let (before, block_size) = (inode.size(), self.block_size as u64);
        let size = before.checked_add(block_size).ok_or(Error::TooLarge)?;
        self.use_pointers(&mut inode)?;
        let Mapped { block, .. } = self.block_for(&mut inode, (before / block_size) as u32)?;
        let mut content = [0; LARGEST_BLOCK];
        put_entry(&mut content, (0, self.block_size), number, kind, name);
        self.write_block(block, &content)?;
        inode.set_size(size);
        let result = self.write_inode(directory, &inode);
        self.name_has_changed(directory, name);
        result
    }

    pub(super) fn remove_name(&self, directory: InodeNumber, name: &[u8]) -> Result<()> {
        let removed = self.change_name_in((directory, &self.read_inode(directory)?), name, |content| {
            let mut before = None;
            let wanted = entries(content).find_map(|entry| match entry {
                Err(error) => Some(Err(error)),
                Ok(entry) if entry.is(name) => Some(Ok((entry.at, entry.space))),
                Ok(entry) => {
                    before = Some((entry.at, entry.space));
                    None
                }
            });
            let Some((at, space)) = wanted.transpose()? else { return Ok(None) };
            match before {
                Some((before, len)) => put_u16(content, before + 4, (len + space) as u16),
                None => put_u32(content, at, 0),
            }
            Ok(Some(()))
        })?;
        removed.ok_or(Error::NotFound)
    }

    pub(super) fn change_name(&self, directory: InodeNumber, name: &[u8], number: InodeNumber, kind: u8) -> Result<()> {
        let changed = self.change_name_in((directory, &self.read_inode(directory)?), name, |content| {
            let Some(Entry { at, .. }) = find_entry(content, |entry| entry.is(name))? else { return Ok(None) };
            put_u32(content, at, number.get());
            content[at + 7] = self.shown_kind(kind);
            Ok(Some(()))
        })?;
        changed.ok_or(Error::NotFound)
    }
}
