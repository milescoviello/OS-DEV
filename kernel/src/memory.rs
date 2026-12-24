use core::ops::Range;

use crate::bindings::vmm_map;

const PAGE: u64 = 4096;
const PHYSICAL_MEMORY: u64 = 0xFFFF_8000_0000_0000;
const WRITABLE: u64 = 1 << 1;
const UNCACHED: u64 = 1 << 4;

/// # Safety
/// `range` holds the registers of a device, and nothing uses it as ordinary memory.
pub unsafe fn map_device<T>(range: Range<u64>) -> *mut T {
    for page in (range.start & !(PAGE - 1)..range.end).step_by(PAGE as usize) {
        // SAFETY: the caller vouches for the range, and this window is for physical memory only.
        unsafe { vmm_map(PHYSICAL_MEMORY + page, page, WRITABLE | UNCACHED) };
    }
    core::ptr::with_exposed_provenance_mut((PHYSICAL_MEMORY + range.start) as usize)
}
