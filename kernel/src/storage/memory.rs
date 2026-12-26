use core::ops::Range;

use disk::{Disk, SECTOR};

use crate::memory::window;
use crate::once::Once;

pub const MOST_LOADED: usize = 4;

static LOADED: Once<[Option<Memory>; MOST_LOADED]> = Once::new();

#[derive(Clone, Copy)]
pub struct Memory {
    start: *mut u8,
    sectors: u64,
}

// SAFETY: whoever made it gave the memory away, and it stays allocated.
unsafe impl Send for Memory {}
// SAFETY: as above. The file systems keep their own changes apart.
unsafe impl Sync for Memory {}

impl Memory {
    /// # Safety
    /// Nobody else uses these bytes any more, for as long as a copy of the disk exists.
    pub unsafe fn new(start: *mut u8, len: usize) -> Self {
        Self { start, sectors: (len / SECTOR) as u64 }
    }

    fn at(&self, first: u64, len: usize) -> Option<*mut u8> {
        let end = first.checked_add((len / SECTOR) as u64)?;
        (end <= self.sectors).then(|| self.start.wrapping_add(first as usize * SECTOR))
    }
}

impl Disk for Memory {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        // SAFETY: `at` checked that the memory holds these sectors.
        unsafe { self.at(first, out.len())?.copy_to_nonoverlapping(out.as_mut_ptr(), out.len()) };
        Some(())
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        // SAFETY: as in `read`.
        unsafe { self.at(first, data.len())?.copy_from_nonoverlapping(data.as_ptr(), data.len()) };
        Some(())
    }
}

/// # Safety
/// The boot loader put disk images into these ranges, and the memory's frames are never given out.
pub unsafe fn keep_loaded(images: &[Range<u64>]) {
    LOADED.get(|| {
        core::array::from_fn(|index| {
            let image = images.get(index)?;
            // SAFETY: passed on to the caller.
            Some(unsafe { Memory::new(window(image.start), (image.end - image.start) as usize) })
        })
    });
}

pub fn loaded() -> impl Iterator<Item = Memory> {
    LOADED.done().into_iter().flatten().copied().flatten()
}
