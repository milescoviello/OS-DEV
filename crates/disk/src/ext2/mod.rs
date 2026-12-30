mod attributes;
mod directory;
mod extents;
mod features;
mod file;
mod format;
mod groups;
mod inode;
mod known;
mod map;
mod names;
mod state;
#[cfg(test)]
mod tests;
mod unnamed;
mod walk;

use features::Features;
pub use file::Run;
pub use format::Shape;
pub use groups::Space;
pub use inode::{Inode, InodeNumber, Node, Time};
pub use known::{Child, Kind, KnownNames, NameIn};
pub use state::LastUse;
pub use unnamed::{IsOpen, path_of};
pub use walk::WayOut;

use core::num::NonZero;
use core::sync::atomic::{AtomicU32, Ordering::*};

use crate::{Disk, SECTOR, Sector, u16_at, u32_at};

const SUPERBLOCK: u64 = 2;
const MAGIC: u16 = 0xEF53;
const LARGEST_BLOCK: usize = 4096;
const MOST_BLOCKS_AT_ONCE: usize = 32;
const LONGEST_NAME: usize = 16;
const NAME_AT: usize = 120;
const FIRST_INODE_BEFORE_REVISION_1: u32 = 11;

type Block = [u8; LARGEST_BLOCK];
pub type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    DiskFailed,
    Damaged,
    NotFound,
    Exists,
    IsDirectory,
    NotDirectory,
    NotEmpty,
    NotSymlink,
    IntoItself,
    BadName,
    LeadsAway,
    TooLarge,
    Full,
    NoMemory,
    Unsupported,
}

impl Error {
    pub fn is_of_the_disk(self) -> bool {
        matches!(self, Self::DiskFailed | Self::Damaged)
    }

    pub fn reason(self) -> &'static core::ffi::CStr {
        match self {
            Self::DiskFailed => c"the disk did not answer",
            Self::Damaged => c"the volume is damaged",
            Self::NotFound => c"no such file",
            Self::Exists => c"the name is taken",
            Self::IsDirectory => c"it is a directory",
            Self::NotDirectory => c"it is not a directory",
            Self::IntoItself => c"a directory cannot go into itself",
            Self::NotEmpty => c"the directory is not empty",
            Self::NotSymlink => c"it is not a symbolic link",
            Self::BadName => c"the name cannot be used",
            Self::LeadsAway => c"the path goes on elsewhere",
            Self::TooLarge => c"it is too large for the volume",
            Self::Full => c"the volume is full",
            Self::NoMemory => c"no memory",
            Self::Unsupported => c"the driver does not support it",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BlockNumber(NonZero<u32>);

impl BlockNumber {
    fn get(self) -> u32 {
        self.0.get()
    }

    fn is_after(self, first: Self, count: u32) -> bool {
        self.get().checked_sub(first.get()) == Some(count)
    }
}

pub struct Volume<D> {
    disk: D,
    start: u64,
    block_size: usize,
    blocks: u32,
    first_block: u32,
    blocks_per_group: u32,
    inodes_per_group: u32,
    inode_size: usize,
    first_inode: u32,
    descriptor_size: usize,
    features: Features,
    names_version: AtomicU32,
    /// Of blocks and of inodes. The groups before these have none that is free.
    full_groups: [AtomicU32; 2],
    name: [u8; LONGEST_NAME],
    number: u32,
    is_open: IsOpen,
    known: &'static dyn KnownNames,
}

impl<D: Disk> Volume<D> {
    pub fn make_room(&self, bytes: usize) {
        self.disk.make_room(bytes);
    }

    pub fn open(disk: D, start: u64) -> Result<Self> {
        let at = start.checked_add(SUPERBLOCK).ok_or(Error::Damaged)?;
        let superblock = read_checked(&disk, at, |sector| u16_at(sector, 56) == MAGIC)?;
        let field = |at| u32_at(&superblock, at);
        let has_revision_1 = field(76) >= 1;
        let block_size = 1024 << field(24).min(3);
        let features = if has_revision_1 { Features::parse(&superblock)? } else { Features::default() };
        let volume = Self {
            disk,
            start,
            block_size,
            blocks: field(4),
            first_block: field(20),
            blocks_per_group: field(32),
            inodes_per_group: field(40),
            inode_size: if has_revision_1 { u16_at(&superblock, 88).into() } else { 128 },
            first_inode: if has_revision_1 { field(84) } else { FIRST_INODE_BEFORE_REVISION_1 },
            descriptor_size: features.descriptor_size(&superblock),
            features,
            names_version: AtomicU32::new(0),
            full_groups: [const { AtomicU32::new(0) }; 2],
            name: core::array::from_fn(|index| superblock[NAME_AT + index]),
            number: 0,
            is_open: |_, _| false,
            known: &known::Nothing,
        };
        let bits_per_block = 1..=block_size as u32 * 8;
        let is_sane = block_size <= LARGEST_BLOCK
            && matches!(volume.inode_size, 128 | 256)
            && matches!(volume.descriptor_size, 32 | 64)
            && volume.blocks > volume.first_block
            && bits_per_block.contains(&volume.blocks_per_group)
            && bits_per_block.contains(&volume.inodes_per_group)
            && start.checked_add(u64::from(volume.blocks) * volume.sectors_per_block()).is_some();
        if is_sane { Ok(volume) } else { Err(Error::Damaged) }
    }

    pub fn can_change(&self) -> bool {
        self.features.can_change
    }

    pub fn name(&self) -> &[u8] {
        self.name.split(|&byte| byte == 0).next().unwrap_or_default()
    }

    pub fn remember_names(mut self, known: &'static dyn KnownNames) -> Self {
        self.known = known;
        self
    }

    fn names_version(&self) -> u32 {
        self.names_version.load(Acquire)
    }

    fn sectors_per_block(&self) -> u64 {
        (self.block_size / SECTOR) as u64
    }

    fn sector_of(&self, block: BlockNumber) -> u64 {
        self.start + u64::from(block.get()) * self.sectors_per_block()
    }

    fn block_at(&self, number: u32) -> Result<Option<BlockNumber>> {
        match NonZero::new(number) {
            Some(number) if number.get() >= self.blocks => Err(Error::Damaged),
            number => Ok(number.map(BlockNumber)),
        }
    }

    fn read(&self, first: u64, out: &mut [u8]) -> Result<()> {
        self.disk.read(first, out).ok_or(Error::DiskFailed)
    }

    fn write_sectors(&self, first: u64, data: &[u8]) -> Result<()> {
        if !self.features.can_change {
            return Err(Error::Unsupported);
        }
        self.disk.write_later(first, data).ok_or(Error::DiskFailed)
    }

    fn read_sector(&self, at: u64) -> Result<Sector> {
        self.disk.sector(at).ok_or(Error::DiskFailed)
    }

    fn read_block(&self, block: BlockNumber, out: &mut Block) -> Result<()> {
        self.read(self.sector_of(block), &mut out[..self.block_size])
    }

    fn write_block(&self, block: BlockNumber, content: &Block) -> Result<()> {
        self.write_sectors(self.sector_of(block), &content[..self.block_size])
    }
}

fn read_checked(disk: &impl Disk, at: u64, is_right: impl Fn(&Sector) -> bool) -> Result<Sector> {
    let mut sector = disk.sector(at).ok_or(Error::DiskFailed)?;
    if !is_right(&sector) {
        disk.read_again(at, &mut sector).ok_or(Error::DiskFailed)?;
    }
    if is_right(&sector) { Ok(sector) } else { Err(Error::Damaged) }
}
