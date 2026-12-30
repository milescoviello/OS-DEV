use super::MAGIC;
use crate::{Disk, SECTOR, put_u16, put_u32};

const DESCRIPTOR: u64 = 32;
const ROOT_INODE: u64 = 1;

/// The descriptors of all groups go into one block, which is enough for 16 GiB in blocks of 4 KiB. There are no copies
/// of them for a repair.
#[derive(Clone, Copy)]
pub struct Shape {
    pub block_size: usize,
    pub inode_size: usize,
    pub has_extents: bool,
    pub blocks: u32,
    pub blocks_per_group: u32,
    pub inodes_per_group: u32,
}

fn change(disk: &impl Disk, byte: u64, change: impl FnOnce(&mut [u8])) -> Option<()> {
    let at = byte / SECTOR as u64;
    let mut sector = disk.sector(at)?;
    change(&mut sector[(byte % SECTOR as u64) as usize..]);
    disk.write(at, &sector)
}

fn use_bits(disk: &impl Disk, bitmap: u64, count: u32) -> Option<()> {
    (0..count.div_ceil(8)).try_for_each(|byte| {
        let bits = (count - byte * 8).min(8);
        change(disk, bitmap + u64::from(byte), |at| at[0] = ((1u16 << bits) - 1) as u8)
    })
}

impl Shape {
    /// What the disk does not have yet has to read as zeros.
    pub fn format(&self, disk: &impl Disk) -> Option<()> {
        let block_size = self.block_size as u64;
        let first = u32::from(self.block_size == 1024);
        let all = self.blocks - first;
        let groups = all.div_ceil(self.blocks_per_group);
        let table_blocks = (self.inodes_per_group as usize * self.inode_size).div_ceil(self.block_size) as u32;
        let (mut free_blocks, mut free_inodes) = (0, 0);
        for group in 0..groups {
            let before = group * self.blocks_per_group;
            let count = (all - before).min(self.blocks_per_group);
            let is_first = group == 0;
            let meta = first + before + if is_first { 2 } else { 0 };
            let used = meta + 2 + table_blocks - first - before + u32::from(is_first);
            let inodes = if is_first { 10 } else { 0 };
            use_bits(disk, u64::from(meta) * block_size, used)?;
            use_bits(disk, u64::from(meta + 1) * block_size, inodes)?;
            change(disk, u64::from(first + 1) * block_size + u64::from(group) * DESCRIPTOR, |at| {
                (0..3).for_each(|index| put_u32(at, index * 4, meta + index as u32));
                put_u16(at, 12, (count - used) as u16);
                put_u16(at, 14, (self.inodes_per_group - inodes) as u16);
                put_u16(at, 16, is_first.into());
            })?;
            free_blocks += count - used;
            free_inodes += self.inodes_per_group - inodes;
        }
        change(disk, 1024, |at| {
            let words = [
                (0, groups * self.inodes_per_group),
                (4, self.blocks),
                (12, free_blocks),
                (16, free_inodes),
                (20, first),
                (24, self.block_size as u32 / 2048),
                (32, self.blocks_per_group),
                (40, self.inodes_per_group),
                (56, MAGIC.into()),
                (76, 1),
                (84, 11),
                (88, self.inode_size as u32),
                (96, if self.has_extents { 0x42 } else { 2 }),
            ];
            words.into_iter().for_each(|(field, value)| put_u32(at, field, value));
        })?;
        self.make_root(disk, first + 4, table_blocks)
    }

    fn make_root(&self, disk: &impl Disk, table: u32, table_blocks: u32) -> Option<()> {
        let block_size = self.block_size as u64;
        let root = table + table_blocks;
        change(disk, u64::from(table) * block_size + ROOT_INODE * self.inode_size as u64, |at| {
            put_u16(at, 0, 0x41ED);
            put_u32(at, 4, self.block_size as u32);
            put_u16(at, 26, 2);
            put_u32(at, 28, (self.block_size / SECTOR) as u32);
            put_u32(at, 40, root);
        })?;
        change(disk, u64::from(root) * block_size, |at| {
            put_u32(at, 0, 2);
            at[4..9].copy_from_slice(&[12, 0, 1, 2, b'.']);
            put_u32(at, 12, 2);
            put_u16(at, 16, (self.block_size - 12) as u16);
            at[18..22].copy_from_slice(b"\x02\x02..");
        })
    }
}
