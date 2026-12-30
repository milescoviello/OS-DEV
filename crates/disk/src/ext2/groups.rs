use core::num::NonZero;
use core::ops::{Range, RangeInclusive};
use core::sync::atomic::Ordering::Relaxed;

use super::features::LARGE_FILES;
use super::{BlockNumber, Error, InodeNumber, LARGEST_BLOCK, Result, SUPERBLOCK, Volume, read_checked};
use crate::{Disk, SECTOR, Sector, put_u16, put_u32, u16_at, u32_at};

const INODE_TABLE: usize = 8;
const DIRECTORIES: usize = 16;

struct Pool {
    number: usize,
    bitmap: usize,
    free_in_group: usize,
    free_in_all: usize,
}

const BLOCKS: Pool = Pool { number: 0, bitmap: 0, free_in_group: 12, free_in_all: 12 };
const INODES: Pool = Pool { number: 1, bitmap: 4, free_in_group: 14, free_in_all: 16 };

fn find_free(bitmap: &[u8], within: Range<u32>, count: u32) -> Option<u32> {
    let (mut bit, mut run) = (within.start, 0);
    while bit < within.end {
        let (byte, shift) = (bitmap[bit as usize / 8], bit % 8);
        if shift == 0 && byte == 0xFF {
            run = 0;
            bit += 8;
            continue;
        }
        run = if byte >> shift & 1 == 0 { run + 1 } else { 0 };
        bit += 1;
        if run == count {
            return Some(bit - count);
        }
    }
    None
}

fn free_from(bitmap: &[u8], first: u32, end: u32) -> u32 {
    (first..end).take_while(|&bit| bitmap[bit as usize / 8] >> (bit % 8) & 1 == 0).count() as u32
}

fn mark(bitmap: &mut [u8], bits: Range<u32>, is_used: bool) {
    for bit in bits {
        let (byte, mask) = (&mut bitmap[bit as usize / 8], 1 << (bit % 8));
        *byte = if is_used { *byte | mask } else { *byte & !mask };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    pub block_size: usize,
    pub blocks: u32,
    pub free_blocks: u32,
    pub inodes: u32,
    pub free_inodes: u32,
}

impl<D: Disk> Volume<D> {
    pub fn space(&self) -> Result<Space> {
        let superblock = self.read_sector(self.start + SUPERBLOCK)?;
        Ok(Space {
            block_size: self.block_size,
            blocks: self.blocks,
            free_blocks: u32_at(&superblock, BLOCKS.free_in_all),
            inodes: u32_at(&superblock, 0),
            free_inodes: u32_at(&superblock, INODES.free_in_all),
        })
    }

    fn groups(&self) -> u32 {
        (self.blocks - self.first_block).div_ceil(self.blocks_per_group)
    }

    fn descriptor_place(&self, group: u32) -> Result<(u64, usize)> {
        if group >= self.groups() {
            return Err(Error::Damaged);
        }
        let table = if self.block_size == 1024 { 2 } else { 1 };
        let first = self.start + table * self.sectors_per_block();
        let per_sector = self.descriptors_per_sector();
        Ok((first + u64::from(group / per_sector), (group % per_sector) as usize * self.descriptor_size))
    }

    fn descriptors_per_sector(&self) -> u32 {
        (SECTOR / self.descriptor_size) as u32
    }

    fn is_inside(&self, block: u32) -> bool {
        (1..self.blocks).contains(&block)
    }

    pub(super) fn inode_table(&self, group: u32) -> Result<BlockNumber> {
        let (at, offset) = self.descriptor_place(group)?;
        let table = |sector: &Sector| u32_at(sector, offset + INODE_TABLE);
        let sector = read_checked(&self.disk, at, |sector| self.is_inside(table(sector)))?;
        self.block_at(table(&sector))?.ok_or(Error::Damaged)
    }

    /// What is written back goes for the neighbours in the sector too, so all of them have to make sense.
    fn read_descriptors(&self, group: u32) -> Result<(u64, usize, Sector)> {
        let (at, offset) = self.descriptor_place(group)?;
        let per_sector = self.descriptors_per_sector();
        let known = (self.groups() - group / per_sector * per_sector) as usize;
        let sector = read_checked(&self.disk, at, |sector| {
            let mut descriptors = sector.chunks(self.descriptor_size).take(known);
            descriptors.all(|descriptor| [0, 4, INODE_TABLE].iter().all(|&at| self.is_inside(u32_at(descriptor, at))))
        })?;
        Ok((at, offset, sector))
    }

    fn change_free_in_all(&self, pool: &Pool, change: i32) -> Result<()> {
        let at = self.start + SUPERBLOCK;
        let mut superblock = self.read_sector(at)?;
        let free = u32_at(&superblock, pool.free_in_all).wrapping_add_signed(change);
        put_u32(&mut superblock, pool.free_in_all, free);
        self.write_sectors(at, &superblock)
    }

    pub(super) fn say_that_files_are_large(&self) -> Result<()> {
        const FEATURES: usize = 100;
        let at = self.start + SUPERBLOCK;
        let mut superblock = self.read_sector(at)?;
        let features = u32_at(&superblock, FEATURES);
        if features & LARGE_FILES != 0 {
            return Ok(());
        }
        put_u32(&mut superblock, FEATURES, features | LARGE_FILES);
        self.write_sectors(at, &superblock)
    }

    /// The first free place with room for the least that is wanted, and with it as much as follows up to the most.
    fn take(
        &self,
        pool: &Pool,
        group: u32,
        within: Range<u32>,
        wanted: RangeInclusive<u32>,
    ) -> Result<Option<(u32, u32)>> {
        let (at, offset, mut descriptors) = self.read_descriptors(group)?;
        let free = u16_at(&descriptors, offset + pool.free_in_group);
        if u32::from(free) < *wanted.start() {
            return Ok(None);
        }
        let map = self.block_at(u32_at(&descriptors, offset + pool.bitmap))?.ok_or(Error::Damaged)?;
        let mut bitmap = [0; LARGEST_BLOCK];
        self.read_block(map, &mut bitmap)?;
        let end = within.end;
        let Some(first) = find_free(&bitmap, within, *wanted.start()) else { return Ok(None) };
        let count = free_from(&bitmap, first, end.min(first + wanted.end()));
        mark(&mut bitmap, first..first + count, true);
        self.write_block(map, &bitmap)?;
        put_u16(&mut descriptors, offset + pool.free_in_group, free - count as u16);
        self.write_sectors(at, &descriptors)?;
        self.change_free_in_all(pool, -(count as i32))?;
        Ok(Some((first, count)))
    }

    fn give_back(&self, pool: &Pool, group: u32, bits: Range<u32>) -> Result<()> {
        self.full_groups[pool.number].fetch_min(group, Relaxed);
        let count = bits.len();
        let (at, offset, mut descriptors) = self.read_descriptors(group)?;
        let map = self.block_at(u32_at(&descriptors, offset + pool.bitmap))?.ok_or(Error::Damaged)?;
        let mut bitmap = [0; LARGEST_BLOCK];
        self.read_block(map, &mut bitmap)?;
        mark(&mut bitmap, bits, false);
        self.write_block(map, &bitmap)?;
        let free = u16_at(&descriptors, offset + pool.free_in_group).wrapping_add(count as u16);
        put_u16(&mut descriptors, offset + pool.free_in_group, free);
        self.write_sectors(at, &descriptors)?;
        self.change_free_in_all(pool, count as i32)
    }

    /// A volume that is half full has hundreds of full groups at its start.
    fn first_group_with_free(&self, pool: &Pool) -> u32 {
        self.full_groups[pool.number].load(Relaxed)
    }

    fn note_full_group(&self, pool: &Pool, group: u32) {
        _ = self.full_groups[pool.number].compare_exchange(group, group + 1, Relaxed, Relaxed);
    }

    pub(super) fn allocate_run(&self, count: u32) -> Result<BlockNumber> {
        self.allocate_some(count, count).map(|(first, _)| first)
    }

    pub(super) fn allocate_some(&self, least: u32, most: u32) -> Result<(BlockNumber, u32)> {
        let all = self.blocks - self.first_block;
        for group in self.first_group_with_free(&BLOCKS)..self.groups() {
            let before = group * self.blocks_per_group;
            let within = 0..self.blocks_per_group.min(all - before);
            if let Some((index, count)) = self.take(&BLOCKS, group, within, least..=most)? {
                let first = self.block_at(self.first_block + before + index)?.ok_or(Error::Damaged)?;
                return Ok((first, count));
            }
            if least == 1 {
                self.note_full_group(&BLOCKS, group);
            }
        }
        Err(Error::Full)
    }

    pub(super) fn allocate_block(&self) -> Result<BlockNumber> {
        self.allocate_run(1)
    }

    pub(super) fn free_blocks(&self, first: BlockNumber, count: u32) -> Result<()> {
        let first = first.get().max(self.first_block) - self.first_block;
        let end = first.saturating_add(count).min(self.blocks - self.first_block);
        let sectors = self.sectors_per_block();
        // Another task can use the blocks as soon as they are given back.
        self.disk.forget(
            self.start + u64::from(self.first_block + first) * sectors,
            u64::from(end.saturating_sub(first)) * sectors,
        );
        let mut next = first;
        while next < end {
            let (group, index) = (next / self.blocks_per_group, next % self.blocks_per_group);
            let part = (end - next).min(self.blocks_per_group - index);
            self.give_back(&BLOCKS, group, index..index + part)?;
            next += part;
        }
        Ok(())
    }

    pub(super) fn allocate_inode(&self) -> Result<InodeNumber> {
        for group in self.first_group_with_free(&INODES)..self.groups() {
            let first = if group == 0 { self.first_inode.saturating_sub(1) } else { 0 };
            if let Some((index, _)) = self.take(&INODES, group, first..self.inodes_per_group, 1..=1)? {
                let number = group.checked_mul(self.inodes_per_group).and_then(|before| before.checked_add(index + 1));
                return number.and_then(NonZero::new).map(InodeNumber).ok_or(Error::Damaged);
            }
            self.note_full_group(&INODES, group);
        }
        Err(Error::Full)
    }

    pub(super) fn free_inode_number(&self, number: InodeNumber) -> Result<()> {
        let (group, index) = self.group_and_index(number);
        self.give_back(&INODES, group, index..index + 1)
    }

    pub(super) fn group_and_index(&self, number: InodeNumber) -> (u32, u32) {
        let before = number.get() - 1;
        (before / self.inodes_per_group, before % self.inodes_per_group)
    }

    pub(super) fn count_directory(&self, number: InodeNumber, change: i16) -> Result<()> {
        let (at, offset, mut descriptors) = self.read_descriptors(self.group_and_index(number).0)?;
        let directories = u16_at(&descriptors, offset + DIRECTORIES).wrapping_add_signed(change);
        put_u16(&mut descriptors, offset + DIRECTORIES, directories);
        self.write_sectors(at, &descriptors)
    }
}
