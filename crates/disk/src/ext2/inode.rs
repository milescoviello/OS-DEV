use alloc::vec::Vec;
use core::num::NonZero;

use super::{BlockNumber, Child, Error, Kind, Result, Volume};
use crate::{Disk, SECTOR, put_u16, put_u32, u16_at, u32_at};

const LARGEST_INODE: usize = 256;
const MAP: usize = 40;
const SIZE_HIGH: usize = 108;
const USER: [usize; 2] = [2, 120];
const GROUP: [usize; 2] = [24, 122];
pub(super) const MAP_LEN: usize = 60;
const KIND: u16 = 0xF000;
const HAS_EXTENTS: u32 = 0x8_0000;
const HAS_INDEX: u32 = 0x1000;

pub(super) const DIRECTORY: u16 = 0x4000;
pub(super) const FILE: u16 = 0x8000;
pub(super) const PIPE: u16 = 0x1000;
pub(super) const SYMLINK: u16 = 0xA000;
pub(super) const SOCKET: u16 = 0xC000;
pub(super) const DEVICE: u16 = 0x2000;
pub(super) const DISK: u16 = 0x6000;
const NEW_NUMBER: usize = MAP + 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct InodeNumber(pub(super) NonZero<u32>);

impl InodeNumber {
    pub(super) const ROOT: Self = Self(NonZero::new(2).unwrap());

    pub fn new(number: u32) -> Option<Self> {
        NonZero::new(number).map(Self)
    }

    pub fn get(self) -> u32 {
        self.0.get()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Time {
    pub seconds: i64,
    pub ns: u32,
}

impl Time {
    pub const fn at_second(seconds: u32) -> Self {
        Self { seconds: seconds as i64, ns: 0 }
    }
}

/// Where a time has its low 32 bits, and where ext4 keeps two more bits of the seconds and the nanoseconds.
struct TimePlace(usize, usize);

const READ: TimePlace = TimePlace(8, 140);
const CHANGED: TimePlace = TimePlace(12, 132);
const MODIFIED: TimePlace = TimePlace(16, 136);
const MADE: TimePlace = TimePlace(144, 148);
const EXTRA_SIZE: usize = 128;
const EXTRA: u16 = 32;

#[derive(Clone)]
pub struct Inode(pub(super) [u8; LARGEST_INODE]);

#[derive(Clone)]
pub struct Node {
    pub number: InodeNumber,
    pub inode: Inode,
}

impl Node {
    pub(super) fn as_child(&self) -> Child {
        let kind = match &self.inode {
            inode if inode.is_directory() => Kind::Directory,
            inode if inode.is_symlink() => Kind::Symlink,
            _ => Kind::Other,
        };
        Child { number: self.number, kind }
    }
}

impl Inode {
    pub(super) fn new(mode: u16, now: Time) -> Self {
        let mut inode = Self([0; LARGEST_INODE]);
        put_u16(&mut inode.0, 0, mode);
        inode.set_links(1);
        put_u16(&mut inode.0, EXTRA_SIZE, EXTRA);
        [READ, CHANGED, MODIFIED, MADE].into_iter().for_each(|place| inode.set_time(&place, now));
        inode
    }

    fn u32_at(&self, at: usize) -> u32 {
        u32_at(&self.0, at)
    }

    fn put(&mut self, at: usize, value: u32) {
        put_u32(&mut self.0, at, value);
    }

    pub fn mode(&self) -> u16 {
        u16_at(&self.0, 0)
    }

    pub fn set_permissions(&mut self, permissions: u16) {
        let mode = self.mode() & KIND | permissions & !KIND;
        put_u16(&mut self.0, 0, mode);
    }

    pub fn is_directory(&self) -> bool {
        self.mode() & KIND == DIRECTORY
    }

    pub fn is_symlink(&self) -> bool {
        self.mode() & KIND == SYMLINK
    }

    pub fn is_socket(&self) -> bool {
        self.mode() & KIND == SOCKET
    }

    pub fn is_pipe(&self) -> bool {
        self.mode() & KIND == PIPE
    }

    pub fn is_disk(&self) -> bool {
        self.mode() & KIND == DISK
    }

    pub fn is_device(&self) -> bool {
        self.mode() & KIND == DEVICE
    }

    pub(super) fn check_is_file(&self) -> Result<()> {
        match self.mode() & KIND {
            FILE => Ok(()),
            DIRECTORY => Err(Error::IsDirectory),
            _ => Err(Error::Unsupported),
        }
    }

    pub(super) fn has_map(&self) -> bool {
        matches!(self.mode() & KIND, FILE | DIRECTORY | SYMLINK)
    }

    /// Linux writes the number in the first place when both parts fit into a byte, and in the second one otherwise.
    pub fn major_and_minor(&self) -> Option<[u32; 2]> {
        (self.is_device() || self.is_disk()).then(|| match (self.u32_at(MAP), self.u32_at(NEW_NUMBER)) {
            (0, new) => [new >> 8 & 0xFFF, new & 0xFF | new >> 12 & 0xF_FF00],
            (old, _) => [old >> 8 & 0xFF, old & 0xFF],
        })
    }

    pub(super) fn set_major_and_minor(&mut self, [major, minor]: [u32; 2]) {
        if major < 256 && minor < 256 {
            self.put(MAP, major << 8 | minor);
        } else {
            self.put(NEW_NUMBER, (minor & 0xFF) | (major & 0xFFF) << 8 | (minor & 0xF_FF00) << 12);
        }
    }

    pub fn user(&self) -> u32 {
        self.in_halves(USER)
    }

    pub fn group(&self) -> u32 {
        self.in_halves(GROUP)
    }

    pub fn set_user(&mut self, user: u32) {
        self.put_in_halves(USER, user);
    }

    pub fn set_group(&mut self, group: u32) {
        self.put_in_halves(GROUP, group);
    }

    fn in_halves(&self, [low, high]: [usize; 2]) -> u32 {
        u32::from(u16_at(&self.0, low)) | u32::from(u16_at(&self.0, high)) << 16
    }

    fn put_in_halves(&mut self, [low, high]: [usize; 2], number: u32) {
        put_u16(&mut self.0, low, number as u16);
        put_u16(&mut self.0, high, (number >> 16) as u16);
    }

    /// The upper half means something else for whatever is not a regular file.
    pub fn size(&self) -> u64 {
        let high = if self.mode() & KIND == FILE { self.u32_at(SIZE_HIGH) } else { 0 };
        u64::from(high) << 32 | u64::from(self.u32_at(4))
    }

    pub(super) fn set_size(&mut self, size: u64) {
        self.put(4, size as u32);
        if self.mode() & KIND == FILE {
            self.put(SIZE_HIGH, (size >> 32) as u32);
        }
    }

    /// Older volumes have inodes of 128 bytes, and what another system wrote can have less behind them.
    fn has_place_for(&self, place: &TimePlace) -> bool {
        place.1 + size_of::<u32>() <= EXTRA_SIZE + usize::from(u16_at(&self.0, EXTRA_SIZE))
    }

    fn time(&self, place: &TimePlace) -> Time {
        const LAST_NS: u32 = 999_999_999;
        let more = if self.has_place_for(place) { self.u32_at(place.1) } else { 0 };
        let seconds = i64::from(self.u32_at(place.0).cast_signed()) + (i64::from(more & 3) << 32);
        Time { seconds, ns: (more >> 2).min(LAST_NS) }
    }

    fn set_time(&mut self, place: &TimePlace, time: Time) {
        let low = time.seconds as u32;
        self.put(place.0, low);
        if self.has_place_for(place) {
            let more = (time.seconds - i64::from(low.cast_signed())) >> 32;
            self.put(place.1, time.ns << 2 | (more & 3) as u32);
        }
    }

    pub fn time_read(&self) -> Time {
        self.time(&READ)
    }

    pub fn set_time_read(&mut self, time: Time) {
        self.set_time(&READ, time);
    }

    pub fn time_modified(&self) -> Time {
        self.time(&MODIFIED)
    }

    pub fn set_time_modified(&mut self, time: Time) {
        self.set_time(&MODIFIED, time);
    }

    pub fn time_changed(&self) -> Time {
        self.time(&CHANGED)
    }

    pub(super) fn set_time_changed(&mut self, now: Time) {
        self.set_time(&CHANGED, now);
    }

    pub fn time_made(&self) -> Option<Time> {
        self.has_place_for(&MADE).then(|| self.time(&MADE)).filter(|&time| time != Time::default())
    }

    pub(super) fn stamp(&mut self, now: Time) {
        self.set_time_changed(now);
        self.set_time_modified(now);
    }

    pub(super) fn time_deleted(&self) -> u32 {
        self.u32_at(20)
    }

    pub(super) fn set_time_deleted(&mut self, time: u32) {
        self.put(20, time);
    }

    pub fn links(&self) -> u16 {
        u16_at(&self.0, 26)
    }

    pub(super) fn set_links(&mut self, links: u16) {
        put_u16(&mut self.0, 26, links);
    }

    pub fn sectors(&self) -> u32 {
        self.u32_at(28)
    }

    pub(super) fn add_blocks<D: Disk>(&mut self, volume: &Volume<D>, count: u32) {
        self.put(28, self.sectors().wrapping_add(count * volume.sectors_per_block() as u32));
    }

    pub(super) fn subtract_blocks<D: Disk>(&mut self, volume: &Volume<D>, count: u32) {
        self.put(28, self.sectors().saturating_sub(count * volume.sectors_per_block() as u32));
    }

    pub(super) fn has_extents(&self) -> bool {
        self.u32_at(32) & HAS_EXTENTS != 0
    }

    pub(super) fn set_has_extents(&mut self, has_extents: bool) {
        let others = self.u32_at(32) & !HAS_EXTENTS;
        self.put(32, if has_extents { others | HAS_EXTENTS } else { others });
    }

    pub(super) fn has_index(&self) -> bool {
        self.u32_at(32) & HAS_INDEX != 0
    }

    pub(super) fn drop_index(&mut self) {
        self.put(32, self.u32_at(32) & !HAS_INDEX);
    }

    pub(super) fn map(&self) -> &[u8] {
        &self.0[MAP..MAP + MAP_LEN]
    }

    pub(super) fn map_mut(&mut self) -> &mut [u8] {
        &mut self.0[MAP..MAP + MAP_LEN]
    }

    pub(super) fn attribute_block(&self) -> u32 {
        self.u32_at(104)
    }

    pub(super) fn set_attribute_block(&mut self, block: Option<BlockNumber>) {
        self.put(104, block.map_or(0, BlockNumber::get));
    }

    fn mark_deleted(&mut self, now: Time) {
        self.set_links(0);
        self.set_time_deleted(now.seconds as u32);
        self.put(28, 0);
        self.map_mut().fill(0);
    }
}

impl<D: Disk> Volume<D> {
    fn inode_place(&self, number: InodeNumber) -> Result<(u64, usize)> {
        let (group, index) = self.group_and_index(number);
        let byte = u64::from(index) * self.inode_size as u64;
        let first = self.sector_of(self.inode_table(group)?);
        Ok((first + byte / SECTOR as u64, (byte % SECTOR as u64) as usize))
    }

    pub(super) fn read_inode(&self, number: InodeNumber) -> Result<Inode> {
        let (at, offset) = self.inode_place(number)?;
        let sector = self.read_sector(at)?;
        let mut inode = Inode([0; LARGEST_INODE]);
        inode.0[..self.inode_size].copy_from_slice(&sector[offset..offset + self.inode_size]);
        Ok(inode)
    }

    pub(super) fn write_inode(&self, number: InodeNumber, inode: &Inode) -> Result<()> {
        let (at, offset) = self.inode_place(number)?;
        let mut sector = self.read_sector(at)?;
        sector[offset..offset + self.inode_size].copy_from_slice(&inode.0[..self.inode_size]);
        self.write_sectors(at, &sector)
    }

    /// A short target is where other files have their map. A longer one has a block, and the size alone does not tell.
    pub(super) fn has_target_in_inode(&self, inode: &Inode) -> bool {
        let for_attributes = if inode.attribute_block() == 0 { 0 } else { self.sectors_per_block() };
        inode.is_symlink() && u64::from(inode.sectors()) <= for_attributes
    }

    pub fn target(&self, inode: &Inode) -> Result<Vec<u8>> {
        if !inode.is_symlink() {
            return Err(Error::NotSymlink);
        }
        // Not on the stack, because each link of a path calls this deeper than the one before.
        let mut target = Vec::new();
        target.try_reserve_exact(self.block_size).map_err(|_| Error::NoMemory)?;
        if self.has_target_in_inode(inode) {
            target.extend_from_slice(inode.map());
        } else {
            target.resize(self.block_size, 0);
            let block = self.block_of(inode, 0)?.ok_or(Error::Damaged)?;
            self.read(self.sector_of(block), &mut target)?;
        }
        let len = inode.size() as usize;
        if len > target.len() {
            return Err(Error::Damaged);
        }
        target.truncate(len);
        Ok(target)
    }

    pub fn node(&self, number: InodeNumber) -> Result<Node> {
        Ok(Node { number, inode: self.read_inode(number)? })
    }

    pub(super) fn delete_inode(&self, number: InodeNumber, inode: &mut Inode, now: Time) -> Result<()> {
        self.free_map(inode)?;
        self.leave_attribute_block(inode)?;
        inode.mark_deleted(now);
        self.write_inode(number, inode)?;
        self.free_inode_number(number)
    }
}
