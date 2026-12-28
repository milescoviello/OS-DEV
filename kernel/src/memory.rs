mod early;
pub mod flush;
pub mod frames;
pub mod heap;
pub mod image;
pub mod space;
pub mod stacks;
pub mod swap;
pub mod tables;
pub mod time_page;

use core::ops::Range;

pub const PAGE: u64 = 4096;
const KERNEL_IMAGE: usize = 0xFFFF_FFFF_8000_0000;
const PHYSICAL_MEMORY: u64 = 0xFFFF_8000_0000_0000;

pub fn window<T>(address: u64) -> *mut T {
    core::ptr::with_exposed_provenance_mut((PHYSICAL_MEMORY + address) as usize)
}

/// # Safety
/// `range` holds the registers of a device, and nothing uses it as ordinary memory.
pub unsafe fn map_device<T>(range: Range<u64>) -> *mut T {
    for page in (range.start & !(PAGE - 1)..range.end).step_by(PAGE as usize) {
        tables::map(tables::root(), PHYSICAL_MEMORY + page, page, tables::WRITABLE | tables::UNCACHED);
    }
    window(range.start)
}

/// # Safety
/// `range` is the memory of a device, and nothing uses it as ordinary memory or counts on the order of its writes.
pub unsafe fn map_memory<T>(range: Range<u64>) -> *mut T {
    for page in (range.start & !(PAGE - 1)..range.end).step_by(PAGE as usize) {
        tables::map(tables::root(), PHYSICAL_MEMORY + page, page, tables::WRITABLE | tables::COMBINES_WRITES);
    }
    window(range.start)
}

/// # Safety
/// The range is memory that nothing writes to while the kernel runs.
pub unsafe fn physical(start: u64, len: usize) -> &'static [u8] {
    // SAFETY: the window maps all of physical memory, and the caller vouches that the range stays as it is.
    unsafe { core::slice::from_raw_parts(window(start), len) }
}
