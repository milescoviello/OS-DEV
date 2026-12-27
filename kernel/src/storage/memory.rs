use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ops::Range;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, Ordering::*};

use disk::sparse::{PAGE, Packed, TABLE_ENTRY, TABLE_HEADER, Table};
use disk::{Disk, SECTOR};

use crate::memory::frames::Frame;
use crate::memory::window;
use crate::once::Once;

/// Two disks can each bring a table along.
pub const MOST_LOADED: usize = 8;
/// The next kernel and its map of the memory go below this.
pub const LOWEST_NEW_PAGE: u64 = 64 << 20;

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

pub struct Sparse {
    pages: Vec<AtomicPtr<u8>>,
    image: u64,
}

impl Sparse {
    fn new(image: u64, count: usize, stored: impl Iterator<Item = (usize, *mut u8)>) -> Option<Self> {
        let mut pages = Vec::new();
        pages.try_reserve_exact(count).ok()?;
        pages.resize_with(count, || AtomicPtr::new(null_mut()));
        stored.for_each(|(index, page)| pages[index] = AtomicPtr::new(page));
        Some(Self { pages, image })
    }

    pub fn image(&self) -> u64 {
        self.image
    }

    pub fn table_size(&self) -> u64 {
        let stored = self.pages.iter().filter(|page| !page.load(Relaxed).is_null()).count();
        (TABLE_HEADER + stored * TABLE_ENTRY) as u64
    }

    /// # Safety
    /// There is room for `table_size`, and nobody wrote to the disk since it was asked for.
    pub unsafe fn write_table(&self, to: u64) {
        let mut stored = 0;
        for (index, page) in self.pages.iter().enumerate() {
            let page = page.load(Acquire);
            if !page.is_null() {
                let frame = (address_of(page) / PAGE as u64) as u32;
                let place = window::<[u8; TABLE_ENTRY]>(to + (TABLE_HEADER + stored * TABLE_ENTRY) as u64);
                // SAFETY: passed on to the caller, as there are no more entries than pages.
                unsafe { place.write_unaligned(Table::entry(index, frame)) };
                stored += 1;
            }
        }
        // SAFETY: as above.
        unsafe { window::<[u8; TABLE_HEADER]>(to).write(Table::header(self.pages.len(), stored, self.image)) };
    }

    fn has(&self, first: u64, len: usize) -> bool {
        let end = first.checked_add((len / SECTOR) as u64);
        end.is_some_and(|end| end <= (self.pages.len() * (PAGE / SECTOR)) as u64)
    }

    fn page_to_write(&self, index: usize) -> Option<*mut u8> {
        let page = self.pages[index].load(Acquire);
        if !page.is_null() {
            return Some(page);
        }
        let frame = Frame::zeroed_from(LOWEST_NEW_PAGE)?;
        let new = window::<u8>(frame.address());
        if let Err(other) = self.pages[index].compare_exchange(null_mut(), new, AcqRel, Acquire) {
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
            let page = self.pages[at / PAGE].load(Acquire);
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
        Self::Whole(Whole { start, sectors: (len / SECTOR) as u64 })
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

fn address_of(page: *mut u8) -> u64 {
    (page.addr() - window::<u8>(0).addr()) as u64
}

/// # Safety
/// An image is there and stays as it is while this is used.
unsafe fn bytes_of<'a>(image: &Range<u64>) -> &'a [u8] {
    // SAFETY: passed on to the caller.
    unsafe { core::slice::from_raw_parts(window(image.start), (image.end - image.start) as usize) }
}

fn sparse_disk(image: &Range<u64>, bytes: &[u8], tables: &[Option<Table>]) -> Option<Sparse> {
    if let Some(table) = tables.iter().flatten().find(|table| table.image() == image.start) {
        let pages = table.entries().map(|(index, frame)| (index, window(u64::from(frame) * PAGE as u64)));
        return Sparse::new(image.start, table.pages(), pages);
    }
    let packed = Packed::parse(bytes)?;
    let pages = packed.stored().map(|(index, place)| (index, window(image.start + place.start as u64)));
    Sparse::new(image.start, packed.pages(), pages)
}

/// # Safety
/// The boot loader, or the kernel before this one, put images into these ranges, and the memory's frames are never given
/// out.
pub unsafe fn keep_loaded(images: &[Range<u64>]) {
    let disk = |index: usize| {
        // SAFETY: passed on to the caller. Nothing is written to a disk yet.
        let bytes = |image: &Range<u64>| unsafe { bytes_of(image) };
        let tables: [Option<Table>; MOST_LOADED] =
            core::array::from_fn(|other| images.get(other).and_then(|image| Table::parse(bytes(image))));
        let image = images.get(index).filter(|_| tables[index].is_none())?;
        if let Some(sparse) = sparse_disk(image, bytes(image), &tables) {
            return Some(Memory::Sparse(Box::leak(Box::new(sparse))));
        }
        // SAFETY: passed on to the caller.
        Some(unsafe { Memory::new(window(image.start), (image.end - image.start) as usize) })
    };
    LOADED.get(|| core::array::from_fn(disk));
}

pub fn is_table(image: &Range<u64>) -> bool {
    // SAFETY: only images are asked about, and the start of one never changes.
    Table::parse(unsafe { bytes_of(image) }).is_some()
}

pub fn sparse_disks() -> impl Iterator<Item = &'static Sparse> {
    loaded().filter_map(|disk| if let Memory::Sparse(sparse) = disk { Some(sparse) } else { None })
}

pub fn loaded() -> impl Iterator<Item = Memory> {
    LOADED.done().into_iter().flatten().copied().flatten()
}
