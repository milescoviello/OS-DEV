use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ops::Range;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, Ordering::*};

use disk::sparse::{PAGE, Packed};
use disk::{Disk, SECTOR};

use crate::memory::frames::Frame;
use crate::memory::window;
use crate::once::Once;

pub const MOST_LOADED: usize = 4;

static LOADED: Once<[Option<Memory>; MOST_LOADED]> = Once::new();

#[derive(Clone, Copy)]
pub enum Memory {
    Whole(Whole),
    Sparse(&'static Sparse),
}

#[derive(Clone, Copy)]
pub struct Whole {
    start: *mut u8,
    sectors: u64,
}

// SAFETY: whoever made it gave the memory away, and it stays allocated.
unsafe impl Send for Whole {}
// SAFETY: as above. The file systems keep their own changes apart.
unsafe impl Sync for Whole {}

impl Whole {
    fn at(&self, first: u64, len: usize) -> Option<*mut u8> {
        let end = first.checked_add((len / SECTOR) as u64)?;
        (end <= self.sectors).then(|| self.start.wrapping_add(first as usize * SECTOR))
    }
}

pub struct Sparse(Vec<AtomicPtr<u8>>);

impl Sparse {
    /// # Safety
    /// As for `Memory::new`.
    unsafe fn new(start: *mut u8, packed: &Packed) -> Option<Self> {
        let mut pages = Vec::new();
        pages.try_reserve_exact(packed.pages()).ok()?;
        pages.resize_with(packed.pages(), || AtomicPtr::new(null_mut()));
        packed.stored().for_each(|(index, place)| pages[index] = AtomicPtr::new(start.wrapping_add(place.start)));
        Some(Self(pages))
    }

    fn has(&self, first: u64, len: usize) -> bool {
        first.checked_add((len / SECTOR) as u64).is_some_and(|end| end <= (self.0.len() * (PAGE / SECTOR)) as u64)
    }

    fn page_to_write(&self, index: usize) -> Option<*mut u8> {
        let page = self.0[index].load(Acquire);
        if !page.is_null() {
            return Some(page);
        }
        let frame = Frame::zeroed()?;
        let new = window::<u8>(frame.address());
        if let Err(other) = self.0[index].compare_exchange(null_mut(), new, AcqRel, Acquire) {
            return Some(other);
        }
        _ = frame.into_address();
        Some(new)
    }

    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        self.has(first, out.len()).then_some(())?;
        let mut at = first as usize * SECTOR;
        let mut rest = out;
        while !rest.is_empty() {
            let (part, after) = rest.split_at_mut((PAGE - at % PAGE).min(rest.len()));
            let page = self.0[at / PAGE].load(Acquire);
            if page.is_null() {
                part.fill(0);
            } else {
                // SAFETY: the page stays allocated, and the part ends in it.
                unsafe { page.add(at % PAGE).copy_to_nonoverlapping(part.as_mut_ptr(), part.len()) };
            }
            at += part.len();
            rest = after;
        }
        Some(())
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        self.has(first, data.len()).then_some(())?;
        let mut at = first as usize * SECTOR;
        let mut rest = data;
        while !rest.is_empty() {
            let (part, after) = rest.split_at((PAGE - at % PAGE).min(rest.len()));
            // SAFETY: as in `read`.
            unsafe {
                self.page_to_write(at / PAGE)?.add(at % PAGE).copy_from_nonoverlapping(part.as_ptr(), part.len())
            };
            at += part.len();
            rest = after;
        }
        Some(())
    }
}

impl Memory {
    /// # Safety
    /// Nobody else uses these bytes any more, for as long as a copy of the disk exists.
    pub unsafe fn new(start: *mut u8, len: usize) -> Self {
        // SAFETY: passed on to the caller. The bytes are only read here.
        let packed = Packed::parse(unsafe { core::slice::from_raw_parts(start, len) });
        // SAFETY: passed on to the caller.
        let sparse = packed.and_then(|packed| unsafe { Sparse::new(start, &packed) });
        match sparse {
            Some(sparse) => Self::Sparse(Box::leak(Box::new(sparse))),
            None => Self::Whole(Whole { start, sectors: (len / SECTOR) as u64 }),
        }
    }
}

impl Disk for Memory {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        match self {
            Self::Sparse(sparse) => sparse.read(first, out),
            Self::Whole(whole) => {
                // SAFETY: `at` checked that the memory holds these sectors.
                unsafe { whole.at(first, out.len())?.copy_to_nonoverlapping(out.as_mut_ptr(), out.len()) };
                Some(())
            }
        }
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        match self {
            Self::Sparse(sparse) => sparse.write(first, data),
            Self::Whole(whole) => {
                // SAFETY: as in `read`.
                unsafe { whole.at(first, data.len())?.copy_from_nonoverlapping(data.as_ptr(), data.len()) };
                Some(())
            }
        }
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
