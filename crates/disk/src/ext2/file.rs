use core::ops::Range;

use super::directory::FILE_ENTRY;
use super::extents::LONGEST;
use super::inode::FILE;
use super::map::Mapped;
use super::{BlockNumber, Error, Inode, LARGEST_BLOCK, MOST_BLOCKS_AT_ONCE, Node, Result, Time, Volume};
use crate::{Disk, SECTOR};

const NEW_FILE: u16 = FILE | 0o644;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub offset_in_file: u64,
    pub offset_on_disk: u64,
    pub bytes: u64,
}

impl<D: Disk> Volume<D> {
    fn blocks_in(&self, size: u64) -> u32 {
        size.div_ceil(self.block_size as u64) as u32
    }

    fn check_size(&self, size: u64) -> Result<u64> {
        // An inode counts its sectors in 32 bits.
        const MOST_BYTES: u64 = (u32::MAX as u64) * SECTOR as u64;
        let most = self.most_blocks() * self.block_size as u64;
        if size <= most.min(MOST_BYTES) { Ok(size) } else { Err(Error::TooLarge) }
    }

    fn size_after(&self, offset: u64, len: usize) -> Result<u64> {
        self.check_size(offset.checked_add(len as u64).ok_or(Error::TooLarge)?)
    }

    /// Older systems take such a size for a negative one, so the volume says that it has a file like this.
    fn note_large_file(&self, size: u64) -> Result<()> {
        if size > i32::MAX as u64 { self.say_that_files_are_large() } else { Ok(()) }
    }

    pub fn read_file(&self, file: &Node, offset: u64, out: &mut [u8]) -> Result<usize> {
        if file.inode.is_directory() {
            return Err(Error::IsDirectory);
        }
        let len = file.inode.size().saturating_sub(offset).min(out.len() as u64) as usize;
        let out = &mut out[..len];
        let mut done = 0;
        while done < len {
            let at = offset + done as u64;
            let (index, within) = ((at / self.block_size as u64) as u32, (at % self.block_size as u64) as usize);
            let rest = &mut out[done..];
            done += match self.block_of(&file.inode, index)? {
                Some(first) if within == 0 && rest.len() >= self.block_size => {
                    let most = (rest.len() / self.block_size).min(MOST_BLOCKS_AT_ONCE) as u32;
                    let len = self.count_in_a_row(&file.inode, index, first, most)? as usize * self.block_size;
                    self.read(self.sector_of(first), &mut rest[..len])?;
                    len
                }
                block => {
                    let len = rest.len().min(self.block_size - within);
                    self.read_part(block, within, &mut rest[..len])?;
                    len
                }
            };
        }
        Ok(len)
    }

    fn read_part(&self, block: Option<BlockNumber>, within: usize, out: &mut [u8]) -> Result<()> {
        let mut content = [0; LARGEST_BLOCK];
        if let Some(block) = block {
            self.read_block(block, &mut content)?;
        }
        out.copy_from_slice(&content[within..within + out.len()]);
        Ok(())
    }

    fn write_content(&self, inode: &mut Inode, offset: u64, data: &[u8]) -> Result<()> {
        let mut done = 0;
        while done < data.len() {
            let at = offset + done as u64;
            let (index, within) = ((at / self.block_size as u64) as u32, (at % self.block_size as u64) as usize);
            let rest = &data[done..];
            done += if within == 0 && rest.len() >= self.block_size {
                self.write_run(inode, index, rest)?
            } else {
                let len = rest.len().min(self.block_size - within);
                self.write_part(inode, index, within, &rest[..len])?;
                len
            };
        }
        Ok(())
    }

    fn write_run(&self, inode: &mut Inode, index: u32, data: &[u8]) -> Result<usize> {
        let most = (data.len() / self.block_size).min(MOST_BLOCKS_AT_ONCE) as u32;
        let (first, count) = self.run_for(inode, index, most)?;
        let len = count as usize * self.block_size;
        self.write_sectors(self.sector_of(first), &data[..len])?;
        Ok(len)
    }

    fn write_part(&self, inode: &mut Inode, index: u32, within: usize, data: &[u8]) -> Result<()> {
        let Mapped { block, is_new } = self.block_for(inode, index)?;
        let mut content = [0; LARGEST_BLOCK];
        if !is_new && index < self.blocks_in(inode.size()) {
            self.read_block(block, &mut content)?;
        }
        content[within..within + data.len()].copy_from_slice(data);
        self.write_block(block, &content)
    }

    pub fn write_at(&self, path: &[u8], offset: u64, data: &[u8], now: Time) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let end = self.size_after(offset, data.len())?;
        self.note_large_file(end)?;
        let mut place = self.place_to_write(path)?;
        let Some(Node { number, mut inode, .. }) = place.existing.take() else {
            let mut inode = Inode::new(NEW_FILE, now);
            inode.set_size(end);
            let fill = |inode: &mut Inode, _| self.write_content(inode, offset, data);
            return self.create(&place, inode, FILE_ENTRY, now, fill).map(|_| ());
        };
        self.use_pointers(&mut inode)?;
        let written = self.write_content(&mut inode, offset, data);
        if written.is_ok() {
            inode.set_size(end.max(inode.size()));
            inode.stamp(now);
        } else {
            let size = inode.size();
            self.cut(&mut inode, size, end.max(size))?;
        }
        written.and(self.write_inode(number, &inode))
    }

    pub fn write_file(&self, path: &[u8], data: &[u8], now: Time) -> Result<()> {
        let size = self.size_after(0, data.len())?;
        self.note_large_file(size)?;
        let mut place = self.place_to_write(path)?;
        let Some(Node { number, mut inode, .. }) = place.existing.take() else {
            let mut inode = Inode::new(NEW_FILE, now);
            inode.set_size(size);
            let fill = |inode: &mut Inode, _| self.write_new_content(inode, data);
            return self.create(&place, inode, FILE_ENTRY, now, fill).map(|_| ());
        };
        self.empty(&mut inode)?;
        let written = self.write_content(&mut inode, 0, data);
        match written {
            Ok(()) => inode.set_size(size),
            Err(_) => self.empty(&mut inode)?,
        }
        inode.stamp(now);
        written.and(self.write_inode(number, &inode))
    }

    fn empty(&self, inode: &mut Inode) -> Result<()> {
        self.free_map(inode)?;
        inode.set_has_extents(false);
        inode.set_size(0);
        Ok(())
    }

    fn write_new_content(&self, inode: &mut Inode, data: &[u8]) -> Result<()> {
        let count = self.blocks_in(data.len() as u64);
        if !self.features.has_extents || !(1..=LONGEST).contains(&count) {
            return self.write_content(inode, 0, data);
        }
        let Ok(first) = self.allocate_run(count) else { return self.write_content(inode, 0, data) };
        self.set_only_extent(inode, first, count);
        let (whole, tail) = data.split_at(data.len() / self.block_size * self.block_size);
        let at = self.sector_of(first);
        for (part, index) in whole.chunks(MOST_BLOCKS_AT_ONCE * self.block_size).zip((0..).step_by(MOST_BLOCKS_AT_ONCE))
        {
            self.write_sectors(at + index * self.sectors_per_block(), part)?;
        }
        if !tail.is_empty() {
            let mut content = [0; LARGEST_BLOCK];
            content[..tail.len()].copy_from_slice(tail);
            let last = self.block_at(first.get() + count - 1)?.ok_or(Error::Damaged)?;
            self.write_block(last, &content)?;
        }
        Ok(())
    }

    pub(super) fn file_to_change(&self, path: &[u8]) -> Result<Node> {
        let node = self.find(path)?;
        if node.inode.is_directory() { Err(Error::IsDirectory) } else { Ok(node) }
    }

    pub fn change_inode(&self, path: &[u8], now: Time, change: impl FnOnce(&mut Inode)) -> Result<()> {
        let mut node = self.find(path)?;
        change(&mut node.inode);
        node.inode.set_time_changed(now);
        self.write_inode(node.number, &node.inode)
    }

    pub fn resize(&self, path: &[u8], size: u64, now: Time) -> Result<()> {
        let size = self.check_size(size)?;
        self.note_large_file(size)?;
        let Node { number, mut inode, .. } = self.file_to_change(path)?;
        let before = inode.size();
        if size == before {
            return Ok(());
        }
        if size < before {
            self.cut(&mut inode, size, before)?;
        }
        inode.set_size(size);
        inode.stamp(now);
        self.write_inode(number, &inode)
    }

    fn clear_in_block(&self, inode: &Inode, bytes: Range<u64>) -> Result<()> {
        let block_size = self.block_size as u64;
        let block = if bytes.is_empty() { None } else { self.block_of(inode, (bytes.start / block_size) as u32)? };
        let Some(block) = block else { return Ok(()) };
        let mut content = [0; LARGEST_BLOCK];
        self.read_block(block, &mut content)?;
        let within = (bytes.start % block_size) as usize;
        content[within..within + (bytes.end - bytes.start) as usize].fill(0);
        self.write_block(block, &content)
    }

    /// A file that grows later shows zeros after its old end, so nothing may stay there.
    fn cut(&self, inode: &mut Inode, size: u64, before: u64) -> Result<()> {
        self.free_range(inode, self.blocks_in(size)..self.blocks_in(before))?;
        self.clear_in_block(inode, size..size.next_multiple_of(self.block_size as u64))
    }

    pub fn punch(&self, path: &[u8], offset: u64, len: u64) -> Result<u32> {
        let end = offset.checked_add(len).filter(|_| len != 0).ok_or(Error::TooLarge)?;
        let Node { number, mut inode, .. } = self.file_to_change(path)?;
        let block_size = self.block_size as u64;
        let end = end.min(u64::from(self.blocks_in(inode.size())) * block_size);
        let start = offset.min(end);
        let whole = start.div_ceil(block_size)..end / block_size;
        if whole.start > whole.end {
            self.clear_in_block(&inode, start..end)?;
            return Ok(0);
        }
        self.clear_in_block(&inode, start..whole.start * block_size)?;
        self.clear_in_block(&inode, whole.end * block_size..end)?;
        let count = self.free_range(&mut inode, whole.start as u32..whole.end as u32)?;
        if count != 0 {
            self.write_inode(number, &inode)?;
        }
        Ok(count)
    }

    pub fn seek(&self, file: &Node, from: u64, wants_hole: bool) -> Result<Option<u64>> {
        if file.inode.is_directory() {
            return Err(Error::IsDirectory);
        }
        let size = file.inode.size();
        if from >= size {
            return Ok(None);
        }
        for index in (from / self.block_size as u64) as u32..self.blocks_in(file.inode.size()) {
            if self.block_of(&file.inode, index)?.is_none() == wants_hole {
                return Ok(Some(from.max(u64::from(index) * self.block_size as u64)));
            }
        }
        Ok(wants_hole.then_some(size))
    }

    pub fn list_runs(&self, file: &Node, mut wants_more: impl FnMut(Run) -> bool) -> Result<()> {
        if file.inode.is_directory() {
            return Err(Error::IsDirectory);
        }
        let bytes = |blocks: u32| u64::from(blocks) * self.block_size as u64;
        let blocks = self.blocks_in(file.inode.size());
        let mut index = 0;
        while index < blocks {
            let Some(first) = self.block_of(&file.inode, index)? else {
                index += 1;
                continue;
            };
            let mut count = 1;
            while index + count < blocks
                && self.block_of(&file.inode, index + count)?.is_some_and(|block| block.is_after(first, count))
            {
                count += 1;
            }
            if !wants_more(Run {
                offset_in_file: bytes(index),
                offset_on_disk: bytes(first.get()),
                bytes: bytes(count),
            }) {
                break;
            }
            index += count;
        }
        Ok(())
    }
}
