use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::cell::UnsafeCell;
use core::ffi::{c_int, c_void};
use core::panic::PanicInfo;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicU32, Ordering::*};

use crate::bindings::{SYS_futex, SYS_sbrk};
use crate::calls::{ask, call};
use crate::heap::{ALIGNMENT, Heap, Source};
use crate::{println, program};

const EXIT_PANIC: i32 = 101;

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("{info}");
    program::exit(EXIT_PANIC)
}

// The two unwinding symbols are only named: with panic = "abort" nothing unwinds.
#[unsafe(no_mangle)]
extern "C" fn rust_eh_personality() {}

#[unsafe(no_mangle)]
extern "C" fn _Unwind_Resume() -> ! {
    program::exit(EXIT_PANIC)
}

struct Break;

// SAFETY: the kernel gives every page of the heap out once, and the heap's end is always a multiple of a page.
unsafe impl Source for Break {
    fn more(&mut self, bytes: usize) -> Option<NonNull<u8>> {
        let start = ask(SYS_sbrk, [bytes as u64]);
        NonNull::new(core::ptr::with_exposed_provenance_mut(usize::try_from(start).ok()?))
    }
}

const FREE: u32 = 0;
const TAKEN: u32 = 1;

pub struct SharedHeap {
    state: AtomicU32,
    heap: UnsafeCell<Heap<Break>>,
}

// SAFETY: `use_heap` lets one thread at a time at the heap.
unsafe impl Sync for SharedHeap {}

#[global_allocator]
pub static HEAP: SharedHeap = SharedHeap { state: AtomicU32::new(FREE), heap: UnsafeCell::new(Heap::new(Break)) };

impl SharedHeap {
    fn futex(&self, operation: u64, value: u32) {
        const FOREVER: u64 = u64::MAX;
        // SAFETY: the kernel only reads the state.
        unsafe { call(SYS_futex, [self.state.as_ptr().addr() as u64, operation, value.into(), FOREVER, 0, 0]) };
    }

    fn use_heap<T>(&self, action: impl FnOnce(&mut Heap<Break>) -> T) -> T {
        const WAIT: u64 = 0;
        const WAKE: u64 = 1;
        const TAKEN_AND_WANTED: u32 = 2;
        if self.state.compare_exchange(FREE, TAKEN, Acquire, Relaxed).is_err() {
            while self.state.swap(TAKEN_AND_WANTED, Acquire) != FREE {
                self.futex(WAIT, TAKEN_AND_WANTED);
            }
        }
        // SAFETY: the state says that nobody else is here.
        let result = action(unsafe { &mut *self.heap.get() });
        if self.state.swap(FREE, Release) == TAKEN_AND_WANTED {
            self.futex(WAKE, 1);
        }
        result
    }

    pub fn allocate(&self, bytes: usize) -> *mut u8 {
        self.use_heap(|heap| heap.allocate(bytes))
    }

    /// # Safety
    /// As for `Heap::free`.
    pub unsafe fn free(&self, start: *mut u8) {
        // SAFETY: passed on to the caller.
        self.use_heap(|heap| unsafe { heap.free(start) });
    }

    /// # Safety
    /// As for `Heap::resize`.
    pub unsafe fn resize(&self, start: *mut u8, bytes: usize) -> *mut u8 {
        // SAFETY: passed on to the caller.
        self.use_heap(|heap| unsafe { heap.resize(start, bytes) })
    }
}

// SAFETY: the blocks are distinct and aligned to 16 bytes, and larger alignments are refused.
unsafe impl GlobalAlloc for SharedHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.align() > ALIGNMENT { core::ptr::null_mut() } else { self.allocate(layout.size()) }
    }

    unsafe fn dealloc(&self, block: *mut u8, _: Layout) {
        // SAFETY: the caller passes a block that `alloc` returned.
        unsafe { self.free(block) }
    }

    unsafe fn realloc(&self, block: *mut u8, _: Layout, bytes: usize) -> *mut u8 {
        // SAFETY: as above.
        unsafe { self.resize(block, bytes) }
    }
}

// Loops over bytes or comparisons of slices would become calls to these functions again, so they are written with string
// instructions.

/// # Safety
/// `from` and `to` point to `len` bytes that do not overlap.
#[unsafe(no_mangle)]
unsafe extern "C" fn memcpy(to: *mut c_void, from: *const c_void, len: usize) -> *mut c_void {
    // SAFETY: passed on to the caller.
    unsafe {
        asm!("rep movsb", inout("rcx") len => _, inout("rdi") to => _, inout("rsi") from => _, options(nostack, preserves_flags))
    };
    to
}

/// # Safety
/// `from` and `to` point to `len` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn memmove(to: *mut c_void, from: *const c_void, len: usize) -> *mut c_void {
    if to.addr().wrapping_sub(from.addr()) >= len {
        // SAFETY: what is read has not been written yet, because `to` is below `from` or behind its end.
        return unsafe { memcpy(to, from, len) };
    }
    let (last_to, last_from) = (to.wrapping_byte_add(len.wrapping_sub(1)), from.wrapping_byte_add(len.wrapping_sub(1)));
    // SAFETY: passed on to the caller. The copy starts at the end.
    unsafe {
        asm!("std", "rep movsb", "cld", inout("rcx") len => _, inout("rdi") last_to => _, inout("rsi") last_from => _, options(nostack))
    };
    to
}

/// # Safety
/// `to` points to `len` writable bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn memset(to: *mut c_void, value: c_int, len: usize) -> *mut c_void {
    // SAFETY: passed on to the caller.
    unsafe {
        asm!("rep stosb", inout("rcx") len => _, inout("rdi") to => _, in("al") value as u8, options(nostack, preserves_flags))
    };
    to
}

fn difference(a: *const u8, b: *const u8, len: usize) -> Option<(u8, u8)> {
    // SAFETY: the callers' pointers have `len` bytes, and every index is below that.
    let pair = |index| unsafe { (a.add(index).read_volatile(), b.add(index).read_volatile()) };
    (0..len).map(pair).find(|(a, b)| a != b)
}

/// # Safety
/// `a` and `b` point to `len` readable bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn memcmp(a: *const c_void, b: *const c_void, len: usize) -> c_int {
    difference(a.cast(), b.cast(), len).map_or(0, |(a, b)| c_int::from(a) - c_int::from(b))
}

/// # Safety
/// `a` and `b` point to `len` readable bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn bcmp(a: *const c_void, b: *const c_void, len: usize) -> c_int {
    difference(a.cast(), b.cast(), len).is_some().into()
}
