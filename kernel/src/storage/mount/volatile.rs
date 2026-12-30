use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use disk::ext2::{Shape, Volume};
use disk::{Disk, SECTOR};

use super::{Format, Mount, Source};
use crate::files::{FileSystem, Path, binds, open_path};
use crate::lock::Lock;
use crate::memory::frames::{self, Frame};
use crate::memory::{PAGE, window};
use crate::once::Once;
use crate::storage::known_names::NAMES;

const PAGES_IN_PART: usize = 512;
const SECTORS_IN_PAGE: u64 = PAGE / SECTOR as u64;
const BLOCKS_PER_GROUP: u32 = 8 * PAGE as u32;
const MOST_GROUPS: u64 = PAGE / 32;
/// The first volumes have the numbers of the disks, and one of these never gets a number again: names and open files of
/// the volume before could still have it.
const FIRST: usize = 1000;
/// The kernel and running programs need some to go on.
const KEPT_FREE: u64 = 64 << 20;

type Part = [Option<Frame>; PAGES_IN_PART];

/// Pages come with the first write to them, and go when the file system says that nobody needs them.
pub struct Volatile {
    parts: Lock<Vec<Option<Box<Part>>>>,
}

static ALL: Lock<Vec<&'static Mount>> = Lock::new(Vec::new());
static SHARED_MEMORY: Once<Option<&'static Mount>> = Once::new();

fn split(at: u64) -> (usize, usize, usize) {
    let page = (at / PAGE) as usize;
    (page / PAGES_IN_PART, page % PAGES_IN_PART, (at % PAGE) as usize)
}

impl Volatile {
    fn new(blocks: u32) -> Option<Self> {
        let mut parts = Vec::new();
        parts.try_reserve_exact((blocks as usize).div_ceil(PAGES_IN_PART)).ok()?;
        parts.resize_with(parts.capacity(), || None);
        Some(Self { parts: Lock::new(parts) })
    }

    fn copy_out(&self, at: u64, out: &mut [u8]) -> Option<()> {
        let (part, page, offset) = split(at);
        let parts = self.parts.lock();
        match parts.get(part)?.as_ref().and_then(|part| part[page].as_ref()) {
            // SAFETY: the lock keeps the frame, and the bytes end in it.
            Some(frame) => unsafe {
                window::<u8>(frame.address()).add(offset).copy_to_nonoverlapping(out.as_mut_ptr(), out.len());
            },
            None => out.fill(0),
        }
        Some(())
    }

    fn add_page(&self, part: usize, page: usize) -> Option<()> {
        if frames::bytes_free() < KEPT_FREE {
            return None;
        }
        let frame = Frame::zeroed()?;
        let mut new_part = Vec::new();
        new_part.try_reserve_exact(PAGES_IN_PART).ok()?;
        new_part.resize_with(PAGES_IN_PART, || None);
        let new_part: Box<Part> = new_part.into_boxed_slice().try_into().ok()?;
        let mut parts = self.parts.lock();
        parts.get_mut(part)?.get_or_insert(new_part)[page].get_or_insert(frame);
        Some(())
    }

    fn copy_in(&self, at: u64, data: &[u8]) -> Option<()> {
        let (part, page, offset) = split(at);
        loop {
            {
                let parts = self.parts.lock();
                if let Some(frame) = parts.get(part)?.as_ref().and_then(|part| part[page].as_ref()) {
                    // SAFETY: as in `copy_out`.
                    unsafe {
                        window::<u8>(frame.address()).add(offset).copy_from_nonoverlapping(data.as_ptr(), data.len());
                    }
                    return Some(());
                }
            }
            self.add_page(part, page)?;
        }
    }

    fn forget_all(&self) {
        let count = self.parts.lock().len();
        for part in 0..count {
            let before = self.parts.lock()[part].take();
            drop(before);
        }
    }
}

/// The parts of a range that lie in one page each, with the place where they start.
fn in_pages(first: u64, len: usize) -> impl Iterator<Item = (u64, core::ops::Range<usize>)> {
    let start = first * SECTOR as u64;
    let mut done = 0;
    core::iter::from_fn(move || {
        let at = start + done as u64;
        let count = ((PAGE - at % PAGE) as usize).min(len - done);
        let range = done..done + count;
        done += count;
        (count > 0).then_some((at, range))
    })
}

impl Disk for Volatile {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        in_pages(first, out.len()).try_for_each(|(at, range)| self.copy_out(at, &mut out[range]))
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        in_pages(first, data.len()).try_for_each(|(at, range)| self.copy_in(at, &data[range]))
    }

    fn forget(&self, first: u64, count: u64) {
        for page in first.div_ceil(SECTORS_IN_PAGE)..(first + count) / SECTORS_IN_PAGE {
            let (part, page, _) = split(page * PAGE);
            let before = self.parts.lock().get_mut(part).and_then(|part| part.as_mut()?[page].take());
            drop(before);
        }
    }
}

pub fn usual_size() -> u64 {
    frames::bytes_of_ram() / 2
}

/// The tables of the volume come on top of what was asked for, as they take no memory until there are many files.
fn shape_for(bytes: u64) -> Shape {
    const INODE_SIZE: usize = 256;
    const INODES_PER_BLOCK: u32 = PAGE as u32 / INODE_SIZE as u32;
    const LEAST_BLOCKS: u64 = 64;
    const MOST_INODES: u32 = BLOCKS_PER_GROUP / 4;
    const AT_THE_START: u32 = 4;
    const MOST_BLOCKS: u32 = MOST_GROUPS as u32 * BLOCKS_PER_GROUP;
    let wanted = (bytes / PAGE).clamp(LEAST_BLOCKS, MOST_BLOCKS.into()) as u32;
    let inodes_per_group = (wanted / 2).next_multiple_of(INODES_PER_BLOCK).min(MOST_INODES);
    let tables = inodes_per_group / INODES_PER_BLOCK + 2;
    let wanted = wanted + AT_THE_START;
    let groups = wanted.div_ceil(BLOCKS_PER_GROUP - tables);
    Shape {
        block_size: PAGE as usize,
        inode_size: INODE_SIZE,
        has_extents: true,
        blocks: (wanted + groups * tables).min(MOST_BLOCKS),
        blocks_per_group: BLOCKS_PER_GROUP,
        inodes_per_group,
    }
}

pub fn add(bytes: u64, permissions: u16) -> Option<&'static Mount> {
    static NEXT: AtomicUsize = AtomicUsize::new(FIRST);
    let shape = shape_for(bytes);
    let source: &'static Volatile = Box::leak(Box::new(Volatile::new(shape.blocks)?));
    shape.format(source)?;
    let index = NEXT.fetch_add(1, Relaxed);
    let volume = Volume::open(Source::Volatile(source), 0).ok()?;
    let volume = volume.keep_open_files(index as u32, open_path::is_open).remember_names(&NAMES);
    let mut all = ALL.lock();
    all.try_reserve(1).ok()?;
    let format = Lock::new(Some(Format::Ext2(volume).keep()));
    let mount = Mount { index, source: Source::Volatile(source), start: 0, format };
    let mount: &'static Mount = Box::leak(Box::new(mount));
    all.push(mount);
    drop(all);
    mount.set_permissions(&Path::EMPTY, permissions).ok()?;
    Some(mount)
}

pub fn remove_unused() {
    let unused = |mount: &&&'static Mount| {
        let name = alloc::format!("/disk{}", mount.index + 1);
        !is_shared_memory(mount) && !binds::leads_to(name.as_bytes()) && !open_path::is_any_open(mount.index)
    };
    let mounts = ALL.lock().clone();
    mounts.iter().filter(unused).for_each(|mount| remove(mount.index));
}

fn is_shared_memory(mount: &Mount) -> bool {
    SHARED_MEMORY.done().is_some_and(|own| own.is_some_and(|own| own.index == mount.index))
}

/// A task can still be in the middle of a call to the volume. It finds only zeros from now on, and the volume itself,
/// without its pages, stays.
fn remove(index: usize) {
    let found = {
        let mut all = ALL.lock();
        let place = all.iter().position(|mount| mount.index == index);
        place.map(|place| all.swap_remove(place))
    };
    if let Some(Mount { source: Source::Volatile(source), .. }) = found {
        source.forget_all();
    }
}

pub fn nth(index: usize) -> Option<&'static Mount> {
    ALL.lock().iter().copied().find(|mount| mount.index == index)
}

pub fn is_one(index: usize) -> bool {
    index >= FIRST
}

pub fn place(index: usize) -> Option<usize> {
    index.checked_sub(FIRST)
}

pub fn shared_memory() -> Option<&'static Mount> {
    const FOR_EVERYBODY: u16 = 0o1777;
    *SHARED_MEMORY.get(|| add(usual_size(), FOR_EVERYBODY))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_has_room_for_what_was_asked() {
        for bytes in [0, 4096, 1 << 20, 100 << 20, (128 << 20) + 5, (256 << 20) - 4096, 8 << 30, 1 << 40] {
            let shape = shape_for(bytes);
            let groups = shape.blocks.div_ceil(BLOCKS_PER_GROUP);
            let tables = groups * (shape.inodes_per_group / 16 + 2) + 4;
            let room = u64::from(shape.blocks - tables) * PAGE;
            assert!(room + 8 * PAGE >= bytes.min(15 << 30) && room <= bytes.max(1 << 20) + PAGE, "{bytes}: {room}");
            assert!((shape.blocks - 1) % BLOCKS_PER_GROUP > shape.inodes_per_group / 16 + 2, "{bytes}");
        }
    }
}
