use core::alloc::{GlobalAlloc, Layout};

use crate::bindings::{free, malloc};

const MALLOC_ALIGN: usize = 16;

struct Heap;

#[global_allocator]
static HEAP: Heap = Heap;

// SAFETY: malloc returns distinct blocks aligned to 16 bytes, and larger alignments are refused.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.align() > MALLOC_ALIGN {
            return core::ptr::null_mut();
        }
        // SAFETY: malloc accepts any size.
        unsafe { malloc(layout.size() as u64) }.cast()
    }

    unsafe fn dealloc(&self, block: *mut u8, _: Layout) {
        // SAFETY: the caller passes a block that `alloc` returned.
        unsafe { free(block.cast()) }
    }
}
