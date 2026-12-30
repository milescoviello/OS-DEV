use alloc::vec::Vec;

use super::{Block, BlockNumber, Error, Inode, LARGEST_BLOCK, Node, Result, Volume};
use crate::{Disk, Sector, put_u16, put_u32, u16_at, u32_at};

const MAGIC: u32 = 0xEA02_0000;
const ENTRY: usize = 16;
const USER: u8 = 1;
const USER_PREFIX: &[u8] = b"user.";
const OLD_INODE: usize = 128;
const NEW_FIELDS: u16 = 32;
const BLOCK_HEADER: usize = 32;
const USERS: usize = 4;
const BLOCKS: usize = 8;
const END: usize = 4;

#[derive(Clone, Copy)]
struct Attribute<'a> {
    space: u8,
    name: &'a [u8],
    value: &'a [u8],
}

impl Attribute<'_> {
    fn is_user(&self, name: &[u8]) -> bool {
        self.space == USER && self.name == name
    }

    fn entry_size(&self) -> usize {
        ENTRY + self.name.len().next_multiple_of(4)
    }

    fn value_size(&self) -> usize {
        self.value.len().next_multiple_of(4)
    }

    fn hash(&self) -> u32 {
        let name = self.name.iter().fold(0u32, |hash, &byte| hash.rotate_left(5) ^ u32::from(byte));
        self.value.chunks(4).fold(name, |hash, part| {
            let mut word = [0; 4];
            word[..part.len()].copy_from_slice(part);
            hash.rotate_left(16) ^ u32::from_le_bytes(word)
        })
    }
}

fn user_name(name: &[u8]) -> Result<&[u8]> {
    name.strip_prefix(USER_PREFIX).filter(|name| (1..=255).contains(&name.len())).ok_or(Error::BadName)
}

/// Offsets of values count from the first entry in an inode, but from the start of the block in a block.
fn parse<'a>(area: &'a [u8], first: usize, values: usize, out: &mut Vec<Attribute<'a>>) -> Result<()> {
    let mut at = first;
    while area.get(at).is_some_and(|&len| len != 0) {
        let entry = area.get(at..at + ENTRY).ok_or(Error::Damaged)?;
        let name = area.get(at + ENTRY..at + ENTRY + usize::from(entry[0])).ok_or(Error::Damaged)?;
        let start = values + usize::from(u16_at(entry, 2));
        let value = start.checked_add(u32_at(entry, 8) as usize).and_then(|end| area.get(start..end));
        out.try_reserve(1).map_err(|_| Error::NoMemory)?;
        out.push(Attribute { space: entry[1], name, value: value.ok_or(Error::Damaged)? });
        at += ENTRY + name.len().next_multiple_of(4);
    }
    Ok(())
}

fn write(area: &mut [u8], first: usize, values: usize, attributes: &[Attribute], has_hash: bool) -> Result<()> {
    let size = END + attributes.iter().map(|attribute| attribute.entry_size() + attribute.value_size()).sum::<usize>();
    if first + size > area.len() {
        return Err(Error::Full);
    }
    let (mut at, mut value_at) = (first, area.len());
    for attribute in attributes {
        value_at -= attribute.value_size();
        area[value_at..value_at + attribute.value.len()].copy_from_slice(attribute.value);
        let entry = &mut area[at..at + attribute.entry_size()];
        entry[0] = attribute.name.len() as u8;
        entry[1] = attribute.space;
        put_u16(entry, 2, (value_at - values) as u16);
        put_u32(entry, 8, attribute.value.len() as u32);
        put_u32(entry, 12, if has_hash { attribute.hash() } else { 0 });
        entry[ENTRY..ENTRY + attribute.name.len()].copy_from_slice(attribute.name);
        at += attribute.entry_size();
    }
    Ok(())
}

impl Inode {
    fn after_new_fields(&self, inode_size: usize) -> Option<usize> {
        let len = u16_at(&self.0, OLD_INODE);
        Some(OLD_INODE + usize::from(len)).filter(|&at| len >= 4 && at + END <= inode_size)
    }

    fn set_own_attributes(&mut self, attributes: &[Attribute]) -> Result<()> {
        put_u16(&mut self.0, OLD_INODE, NEW_FIELDS);
        let start = OLD_INODE + usize::from(NEW_FIELDS);
        self.0[start..].fill(0);
        if attributes.is_empty() {
            return Ok(());
        }
        let first = start + END;
        write(&mut self.0, first, first, attributes, false)?;
        put_u32(&mut self.0, start, MAGIC);
        Ok(())
    }
}

impl<D: Disk> Volume<D> {
    fn attributes<'a>(&self, inode: &'a Inode, content: &'a mut Block) -> Result<Vec<Attribute<'a>>> {
        let mut attributes = Vec::new();
        if self.inode_size == OLD_INODE {
            return Err(Error::Unsupported);
        }
        if let Some(start) = inode.after_new_fields(self.inode_size).filter(|&at| u32_at(&inode.0, at) == MAGIC) {
            parse(&inode.0[..self.inode_size], start + END, start + END, &mut attributes)?;
        }
        if let Some(block) = self.block_at(inode.attribute_block())? {
            self.read_block(block, content)?;
            if u32_at(content, 0) != MAGIC {
                return Err(Error::Damaged);
            }
            parse(&content[..self.block_size], BLOCK_HEADER, 0, &mut attributes)?;
        }
        Ok(attributes)
    }

    /// Linux lets files with the same attributes share a block.
    fn attribute_block_users(&self, block: BlockNumber) -> Result<(Sector, u32)> {
        let header = self.read_sector(self.sector_of(block))?;
        let users = u32_at(&header, USERS);
        Ok((header, users))
    }

    pub(super) fn leave_attribute_block(&self, inode: &mut Inode) -> Result<()> {
        let Some(block) = self.block_at(inode.attribute_block())? else { return Ok(()) };
        let (mut header, users) = self.attribute_block_users(block)?;
        if users > 1 {
            put_u32(&mut header, USERS, users - 1);
            self.write_sectors(self.sector_of(block), &header)?;
        } else {
            self.free_blocks(block, 1)?;
        }
        inode.set_attribute_block(None);
        inode.subtract_blocks(self, 1);
        Ok(())
    }

    fn own_attribute_block(&self, inode: &mut Inode) -> Result<BlockNumber> {
        if let Some(block) = self.block_at(inode.attribute_block())? {
            if self.attribute_block_users(block)?.1 <= 1 {
                return Ok(block);
            }
            self.leave_attribute_block(inode)?;
        }
        let block = self.allocate_block()?;
        inode.set_attribute_block(Some(block));
        inode.add_blocks(self, 1);
        Ok(block)
    }

    fn set_attributes(&self, inode: &mut Inode, attributes: &[Attribute]) -> Result<()> {
        if inode.set_own_attributes(attributes).is_ok() {
            return self.leave_attribute_block(inode);
        }
        let mut content = [0; LARGEST_BLOCK];
        [(0, MAGIC), (USERS, 1), (BLOCKS, 1)].into_iter().for_each(|(at, word)| put_u32(&mut content, at, word));
        write(&mut content[..self.block_size], BLOCK_HEADER, 0, attributes, true)?;
        let block = self.own_attribute_block(inode)?;
        self.write_block(block, &content)
    }

    fn change_attribute(&self, path: &[u8], name: &[u8], value: Option<&[u8]>) -> Result<()> {
        let name = user_name(name)?;
        let node = self.find(path)?;
        if !node.inode.is_directory() {
            node.inode.check_is_file()?;
        }
        let mut content = [0; LARGEST_BLOCK];
        let mut attributes = self.attributes(&node.inode, &mut content)?;
        let before = attributes.len();
        attributes.retain(|attribute| !attribute.is_user(name));
        if value.is_none() && attributes.len() == before {
            return Err(Error::NotFound);
        }
        attributes.try_reserve(1).map_err(|_| Error::NoMemory)?;
        attributes.extend(value.map(|value| Attribute { space: USER, name, value }));
        let mut inode = node.inode.clone();
        self.set_attributes(&mut inode, &attributes)?;
        self.write_inode(node.number, &inode)
    }

    pub fn attribute<T>(&self, node: &Node, name: &[u8], show: impl FnOnce(&[u8]) -> T) -> Result<T> {
        let name = user_name(name)?;
        let mut content = [0; LARGEST_BLOCK];
        let attributes = self.attributes(&node.inode, &mut content)?;
        let found = attributes.iter().find(|attribute| attribute.is_user(name)).ok_or(Error::NotFound)?;
        Ok(show(found.value))
    }

    pub fn list_attributes(&self, node: &Node, mut show: impl FnMut(&[u8])) -> Result<()> {
        let mut content = [0; LARGEST_BLOCK];
        for attribute in self.attributes(&node.inode, &mut content)?.iter().filter(|attribute| attribute.space == USER)
        {
            [USER_PREFIX, attribute.name, b"\0"].into_iter().for_each(&mut show);
        }
        Ok(())
    }

    pub fn set_attribute(&self, path: &[u8], name: &[u8], value: &[u8]) -> Result<()> {
        self.change_attribute(path, name, Some(value))
    }

    pub fn remove_attribute(&self, path: &[u8], name: &[u8]) -> Result<()> {
        self.change_attribute(path, name, None)
    }
}
