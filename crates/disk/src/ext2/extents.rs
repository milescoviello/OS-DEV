use core::ops::Range;

use super::inode::MAP_LEN;
use super::map::Freed;
use super::{BlockNumber, Error, Inode, LARGEST_BLOCK, Result, Volume};
use crate::{Disk, put_u16, put_u32, u16_at, u32_at};

const MAGIC: u16 = 0xF30A;
const ENTRY: usize = 12;
const DEEPEST: usize = 5;
const MOST_IN_INODE: usize = MAP_LEN / ENTRY - 1;
/// A longer one was given its blocks but never written.
pub(super) const LONGEST: u32 = 1 << 15;

#[derive(Clone, Copy, Default)]
struct Extent {
    first: u32,
    count: u32,
    is_written: bool,
    block: u32,
}

enum Step {
    Block(u32),
    Node(u32),
}

impl Extent {
    fn parse(entry: &[u8; ENTRY]) -> Self {
        let len = u32::from(u16_at(entry, 4));
        let is_written = len <= LONGEST;
        let count = if is_written { len } else { len - LONGEST };
        Self { first: u32_at(entry, 0), count, is_written, block: u32_at(entry, 8) }
    }

    fn write(self, entry: &mut [u8]) {
        let len = if self.is_written { self.count } else { self.count + LONGEST };
        put_u32(entry, 0, self.first);
        put_u16(entry, 4, len as u16);
        put_u16(entry, 6, 0);
        put_u32(entry, 8, self.block);
    }

    fn end(self) -> u32 {
        self.first.saturating_add(self.count)
    }

    fn part(self, within: Range<u32>) -> Option<Self> {
        let first = self.first.max(within.start);
        let count = self.end().min(within.end).checked_sub(first).filter(|&count| count != 0)?;
        Some(Self { first, count, block: self.block.wrapping_add(first - self.first), ..self })
    }
}

fn entries(node: &[u8]) -> Result<impl Iterator<Item = &[u8; ENTRY]>> {
    let (header, entries) = node.as_chunks::<ENTRY>().0.split_first().ok_or(Error::Damaged)?;
    if u16_at(header, 0) != MAGIC {
        return Err(Error::Damaged);
    }
    Ok(entries.iter().take(u16_at(header, 2).into()))
}

fn is_leaf(node: &[u8]) -> bool {
    u16_at(node, 6) == 0
}

fn step(node: &[u8], index: u32) -> Result<Step> {
    let mut entries = entries(node)?;
    if is_leaf(node) {
        let extent = entries.map(Extent::parse).find_map(|extent| extent.part(index..index.saturating_add(1)));
        return Ok(Step::Block(extent.filter(|extent| extent.is_written).map_or(0, |extent| extent.block)));
    }
    let child = entries.by_ref().take_while(|entry| u32_at(*entry, 0) <= index).last();
    Ok(child.map_or(Step::Block(0), |entry| Step::Node(u32_at(entry, 4))))
}

fn own_extents(inode: &Inode) -> Result<([Extent; MOST_IN_INODE], usize)> {
    let mut extents = [Extent::default(); MOST_IN_INODE];
    let entries = entries(inode.map())?;
    if !is_leaf(inode.map()) {
        return Err(Error::Unsupported);
    }
    let count = extents.iter_mut().zip(entries).map(|(extent, entry)| *extent = Extent::parse(entry)).count();
    Ok((extents, count))
}

fn set_count(inode: &mut Inode, count: usize) {
    put_u16(inode.map_mut(), 2, count as u16);
}

impl<D: Disk> Volume<D> {
    pub(super) fn block_in_extents(&self, inode: &Inode, index: u32) -> Result<Option<BlockNumber>> {
        match step(inode.map(), index)? {
            Step::Block(number) => self.block_at(number),
            Step::Node(child) => self.block_below(child, index),
        }
    }

    fn block_below(&self, mut child: u32, index: u32) -> Result<Option<BlockNumber>> {
        let mut node = [0; LARGEST_BLOCK];
        for _ in 0..DEEPEST {
            let block = self.block_at(child)?.ok_or(Error::Damaged)?;
            self.read_block(block, &mut node)?;
            match step(&node[..self.block_size], index)? {
                Step::Block(number) => return self.block_at(number),
                Step::Node(next) => child = next,
            }
        }
        Err(Error::Damaged)
    }

    pub(super) fn set_only_extent(&self, inode: &mut Inode, block: BlockNumber, count: u32) {
        let map = inode.map_mut();
        map.fill(0);
        put_u16(map, 0, MAGIC);
        put_u16(map, 2, 1);
        put_u16(map, 4, MOST_IN_INODE as u16);
        Extent { first: 0, count, is_written: true, block: block.get() }.write(&mut map[ENTRY..]);
        inode.set_has_extents(true);
        inode.add_blocks(self, count);
    }

    pub(super) fn free_in_extents(&self, inode: &mut Inode, indices: Range<u32>) -> Result<u32> {
        let (extents, before) = own_extents(inode)?;
        let mut left = [Extent::default(); MOST_IN_INODE + 1];
        let mut count = 0;
        for extent in &extents[..before] {
            for part in [0..indices.start, indices.end..u32::MAX].into_iter().filter_map(|kept| extent.part(kept)) {
                *left.get_mut(count).ok_or(Error::TooLarge)? = part;
                count += 1;
            }
        }
        if count > MOST_IN_INODE {
            return Err(Error::TooLarge);
        }
        let mut freed = Freed::new(self);
        for part in extents[..before].iter().filter_map(|extent| extent.part(indices.clone())) {
            let block = self.block_at(part.block)?.ok_or(Error::Damaged)?;
            freed.add(block, part.count)?;
        }
        let entries = inode.map_mut()[ENTRY..].as_chunks_mut::<ENTRY>().0;
        for (entry, extent) in entries.iter_mut().zip(&left[..count.max(before)]) {
            if extent.count == 0 { put_u16(entry, 4, 0) } else { extent.write(entry) }
        }
        set_count(inode, count);
        freed.finish()
    }

    /// What is written later need not lie next to the rest, and an inode holds only a few extents.
    pub(super) fn use_pointers(&self, inode: &mut Inode) -> Result<()> {
        if !inode.has_extents() {
            return Ok(());
        }
        let (extents, count) = own_extents(inode)?;
        let mut changed = inode.clone();
        changed.map_mut().fill(0);
        changed.set_has_extents(false);
        let result = extents[..count].iter().try_for_each(|extent| self.point_to(&mut changed, *extent));
        if result.is_err() {
            _ = self.free_tables(&changed);
            return result;
        }
        *inode = changed;
        Ok(())
    }

    fn point_to(&self, inode: &mut Inode, extent: Extent) -> Result<()> {
        let first = self.block_at(extent.block)?.ok_or(Error::Damaged)?;
        if !extent.is_written {
            self.free_blocks(first, extent.count)?;
            inode.subtract_blocks(self, extent.count);
            return Ok(());
        }
        for index in 0..extent.count {
            let block = self.block_at(first.get().saturating_add(index))?.ok_or(Error::Damaged)?;
            self.set_block(inode, extent.first.saturating_add(index), block)?;
        }
        Ok(())
    }
}
