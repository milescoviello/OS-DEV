use core::ops::Range;

use super::{BlockNumber, Error, Inode, LARGEST_BLOCK, Result, Volume};
use crate::{Disk, SECTOR, put_u32, u32_at};

const POINTER: usize = 4;
const POINTERS_PER_SECTOR: u32 = (SECTOR / POINTER) as u32;
const DIRECT: u32 = 12;
const DEEPEST: usize = 3;

struct Route {
    root: usize,
    indices: [u32; DEEPEST],
    depth: usize,
}

#[derive(Clone, Copy)]
enum Slot {
    Inode(usize),
    Table(BlockNumber, u32),
}

pub(super) struct Mapped {
    pub(super) block: BlockNumber,
    pub(super) is_new: bool,
}

/// Blocks in a row are freed together: each time costs three writes.
pub(super) struct Freed<'a, D> {
    volume: &'a Volume<D>,
    first: Option<BlockNumber>,
    in_a_row: u32,
    count: u32,
}

impl<'a, D: Disk> Freed<'a, D> {
    pub(super) fn new(volume: &'a Volume<D>) -> Self {
        Self { volume, first: None, in_a_row: 0, count: 0 }
    }

    pub(super) fn add(&mut self, block: BlockNumber, count: u32) -> Result<()> {
        if !self.first.is_some_and(|first| block.is_after(first, self.in_a_row)) {
            self.flush()?;
            self.first = Some(block);
        }
        self.in_a_row += count;
        self.count += count;
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        let count = core::mem::take(&mut self.in_a_row);
        self.first.take().map_or(Ok(()), |first| self.volume.free_blocks(first, count))
    }

    pub(super) fn finish(mut self) -> Result<u32> {
        self.flush()?;
        Ok(self.count)
    }
}

impl<D: Disk> Volume<D> {
    fn pointers_per_block(&self) -> u32 {
        (self.block_size / POINTER) as u32
    }

    pub(super) fn most_blocks(&self) -> u64 {
        let per_block = u64::from(self.pointers_per_block());
        let all: u64 =
            (0..=DEEPEST as u32).map(|depth| if depth == 0 { DIRECT.into() } else { per_block.pow(depth) }).sum();
        all.min(u32::MAX.into())
    }

    fn route(&self, index: u32) -> Option<Route> {
        if index < DIRECT {
            return Some(Route { root: index as usize, indices: [0; DEEPEST], depth: 0 });
        }
        let per_block = u64::from(self.pointers_per_block());
        let (mut rest, mut span) = (u64::from(index - DIRECT), 1);
        for depth in 1..=DEEPEST {
            span *= per_block;
            if rest < span {
                let mut indices = [0; DEEPEST];
                for index in indices[..depth].iter_mut().rev() {
                    *index = (rest % per_block) as u32;
                    rest /= per_block;
                }
                return Some(Route { root: DIRECT as usize + depth - 1, indices, depth });
            }
            rest -= span;
        }
        None
    }

    fn pointer(&self, inode: &Inode, slot: Slot) -> Result<Option<BlockNumber>> {
        self.block_at(match slot {
            Slot::Inode(index) => u32_at(inode.map(), index * POINTER),
            Slot::Table(table, index) => {
                let sector = self.read_sector(self.sector_of(table) + u64::from(index / POINTERS_PER_SECTOR))?;
                u32_at(&sector, (index % POINTERS_PER_SECTOR) as usize * POINTER)
            }
        })
    }

    fn set_pointer(&self, inode: &mut Inode, slot: Slot, block: Option<BlockNumber>) -> Result<()> {
        self.set_pointers(inode, slot, core::iter::once(block.map_or(0, BlockNumber::get)))
    }

    /// The slots lie in the inode or in one sector of a table, so all of them cost one write.
    fn set_pointers(&self, inode: &mut Inode, slot: Slot, values: impl Iterator<Item = u32>) -> Result<()> {
        match slot {
            Slot::Inode(index) => {
                (index..).zip(values).for_each(|(index, value)| put_u32(inode.map_mut(), index * POINTER, value));
            }
            Slot::Table(table, index) => {
                let at = self.sector_of(table) + u64::from(index / POINTERS_PER_SECTOR);
                let mut sector = self.read_sector(at)?;
                for (index, value) in (index % POINTERS_PER_SECTOR..).zip(values) {
                    put_u32(&mut sector, index as usize * POINTER, value);
                }
                self.write_sectors(at, &sector)?;
            }
        }
        Ok(())
    }

    fn count_empty(&self, inode: &Inode, slot: Slot, most: u32) -> Result<u32> {
        let is_empty = |pointer: &[u8; POINTER]| *pointer == [0; POINTER];
        let count = |pointers: &[u8], from: usize| {
            let pointers = pointers.as_chunks().0.iter().skip(from).take(most as usize);
            pointers.take_while(|pointer| is_empty(pointer)).count() as u32
        };
        Ok(match slot {
            Slot::Inode(index) => count(&inode.map()[..DIRECT as usize * POINTER], index),
            Slot::Table(table, index) => {
                let sector = self.read_sector(self.sector_of(table) + u64::from(index / POINTERS_PER_SECTOR))?;
                count(&sector, (index % POINTERS_PER_SECTOR) as usize)
            }
        })
    }

    /// Up to `most` blocks in a row for this part of the file. New ones are taken together: each time costs four writes.
    pub(super) fn run_for(&self, inode: &mut Inode, index: u32, most: u32) -> Result<(BlockNumber, u32)> {
        let slot = self.make_slot(inode, index)?;
        if let Some(first) = self.pointer(inode, slot)? {
            return Ok((first, self.count_in_a_row(inode, index, first, most)?));
        }
        let (first, count) = self.allocate_some(1, self.count_empty(inode, slot, most)?)?;
        let numbers = (first.get()..).take(count as usize);
        self.set_pointers(inode, slot, numbers).inspect_err(|_| _ = self.free_blocks(first, count))?;
        inode.add_blocks(self, count);
        Ok((first, count))
    }

    fn find_slot(&self, inode: &Inode, index: u32) -> Result<Option<Slot>> {
        let route = self.route(index).ok_or(Error::TooLarge)?;
        let mut slot = Slot::Inode(route.root);
        for &index in &route.indices[..route.depth] {
            let Some(table) = self.pointer(inode, slot)? else { return Ok(None) };
            slot = Slot::Table(table, index);
        }
        Ok(Some(slot))
    }

    fn allocate_table(&self) -> Result<BlockNumber> {
        let table = self.allocate_block()?;
        self.write_block(table, &[0; LARGEST_BLOCK]).inspect_err(|_| _ = self.free_blocks(table, 1))?;
        Ok(table)
    }

    fn make_slot(&self, inode: &mut Inode, index: u32) -> Result<Slot> {
        let route = self.route(index).ok_or(Error::TooLarge)?;
        let mut slot = Slot::Inode(route.root);
        for &index in &route.indices[..route.depth] {
            let table = match self.pointer(inode, slot)? {
                Some(table) => table,
                None => {
                    let table = self.allocate_table()?;
                    self.set_pointer(inode, slot, Some(table)).inspect_err(|_| _ = self.free_blocks(table, 1))?;
                    inode.add_blocks(self, 1);
                    table
                }
            };
            slot = Slot::Table(table, index);
        }
        Ok(slot)
    }

    pub(super) fn set_block(&self, inode: &mut Inode, index: u32, block: BlockNumber) -> Result<()> {
        let slot = self.make_slot(inode, index)?;
        self.set_pointer(inode, slot, Some(block))
    }

    pub(super) fn block_of(&self, inode: &Inode, index: u32) -> Result<Option<BlockNumber>> {
        if inode.has_extents() {
            return self.block_in_extents(inode, index);
        }
        match self.find_slot(inode, index)? {
            Some(slot) => self.pointer(inode, slot),
            None => Ok(None),
        }
    }

    /// One read of a table serves every pointer in the same sector.
    pub(super) fn count_in_a_row(&self, inode: &Inode, index: u32, first: BlockNumber, most: u32) -> Result<u32> {
        let mut count = 1;
        while count < most {
            let next = index + count;
            let slot = if inode.has_extents() { None } else { self.find_slot(inode, next)? };
            let Some(Slot::Table(table, at)) = slot else {
                if !self.block_of(inode, next)?.is_some_and(|block| block.is_after(first, count)) {
                    break;
                }
                count += 1;
                continue;
            };
            let sector = self.read_sector(self.sector_of(table) + u64::from(at / POINTERS_PER_SECTOR))?;
            for at in (at % POINTERS_PER_SECTOR..POINTERS_PER_SECTOR).take((most - count) as usize) {
                let block = self.block_at(u32_at(&sector, at as usize * POINTER))?;
                if !block.is_some_and(|block| block.is_after(first, count)) {
                    return Ok(count);
                }
                count += 1;
            }
        }
        Ok(count)
    }

    pub(super) fn block_for(&self, inode: &mut Inode, index: u32) -> Result<Mapped> {
        let slot = self.make_slot(inode, index)?;
        if let Some(block) = self.pointer(inode, slot)? {
            return Ok(Mapped { block, is_new: false });
        }
        let block = self.allocate_block()?;
        self.set_pointer(inode, slot, Some(block)).inspect_err(|_| _ = self.free_blocks(block, 1))?;
        inode.add_blocks(self, 1);
        Ok(Mapped { block, is_new: true })
    }

    pub(super) fn free_range(&self, inode: &mut Inode, indices: Range<u32>) -> Result<u32> {
        let count = if inode.has_extents() {
            self.free_in_extents(inode, indices)?
        } else {
            let mut freed = Freed::new(self);
            for index in indices {
                let Some(slot) = self.find_slot(inode, index)? else { continue };
                let Some(block) = self.pointer(inode, slot)? else { continue };
                self.set_pointer(inode, slot, None)?;
                freed.add(block, 1)?;
            }
            freed.finish()?
        };
        inode.subtract_blocks(self, count);
        Ok(count)
    }

    fn free_tree(&self, freed: &mut Freed<D>, root: u32, depth: usize, keeps_content: bool) -> Result<()> {
        let Some(block) = self.block_at(root)? else { return Ok(()) };
        if depth > usize::from(keeps_content) {
            let first = self.sector_of(block);
            for at in first..first + self.sectors_per_block() {
                for pointer in self.read_sector(at)?.as_chunks::<POINTER>().0 {
                    self.free_tree(freed, u32::from_le_bytes(*pointer), depth - 1, keeps_content)?;
                }
            }
        }
        if depth > 0 || !keeps_content { freed.add(block, 1) } else { Ok(()) }
    }

    fn free_trees(&self, inode: &Inode, keeps_content: bool) -> Result<u32> {
        let mut freed = Freed::new(self);
        for (index, root) in inode.map().as_chunks::<POINTER>().0.iter().enumerate() {
            let depth = (index + 1).saturating_sub(DIRECT as usize);
            self.free_tree(&mut freed, u32::from_le_bytes(*root), depth, keeps_content)?;
        }
        freed.finish()
    }

    pub(super) fn free_map(&self, inode: &mut Inode) -> Result<()> {
        if self.has_target_in_inode(inode) || !inode.has_map() {
            return Ok(());
        }
        let count = if inode.has_extents() {
            self.free_in_extents(inode, 0..u32::MAX)?
        } else {
            self.free_trees(inode, false)?
        };
        inode.subtract_blocks(self, count);
        inode.map_mut().fill(0);
        Ok(())
    }

    pub(super) fn free_tables(&self, inode: &Inode) -> Result<()> {
        self.free_trees(inode, true).map(|_| ())
    }
}
