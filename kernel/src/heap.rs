use core::alloc::{GlobalAlloc, Layout};

use crate::bindings::{kfree, kmalloc};

const KMALLOC_ALIGN: usize = 16;

struct Heap;

#[global_allocator]
static HEAP: Heap = Heap;

// SAFETY: kmalloc returns distinct blocks aligned to 16 bytes, and larger alignments are refused.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.align() > KMALLOC_ALIGN {
            return core::ptr::null_mut();
        }
        // SAFETY: kmalloc accepts any size.
        unsafe { kmalloc(layout.size()) }.cast()
    }

    unsafe fn dealloc(&self, block: *mut u8, _: Layout) {
        // SAFETY: the caller passes a block that `alloc` returned.
        unsafe { kfree(block.cast()) }
    }
}
