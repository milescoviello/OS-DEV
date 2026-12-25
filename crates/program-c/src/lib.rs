#![no_std]

extern crate capi;

use core::ffi::{c_ulong, c_void};
use core::ptr::null_mut;

use ulib::runtime::HEAP;

#[unsafe(no_mangle)]
extern "C" fn malloc(bytes: c_ulong) -> *mut c_void {
    HEAP.allocate(bytes as usize).cast()
}

#[unsafe(no_mangle)]
extern "C" fn calloc(count: c_ulong, bytes: c_ulong) -> *mut c_void {
    let Some(bytes) = count.checked_mul(bytes) else { return null_mut() };
    let start = malloc(bytes);
    if !start.is_null() {
        // SAFETY: the block has that many bytes.
        unsafe { start.write_bytes(0, bytes as usize) };
    }
    start
}

/// # Safety
/// `start` is null or came from one of these functions, and nothing uses it any more.
#[unsafe(no_mangle)]
unsafe extern "C" fn free(start: *mut c_void) {
    if !start.is_null() {
        // SAFETY: passed on to the caller.
        unsafe { HEAP.free(start.cast()) };
    }
}

/// # Safety
/// As for `free`, unless the result is null.
#[unsafe(no_mangle)]
unsafe extern "C" fn realloc(start: *mut c_void, bytes: c_ulong) -> *mut c_void {
    if start.is_null() {
        return malloc(bytes);
    }
    if bytes == 0 {
        // SAFETY: passed on to the caller.
        unsafe { free(start) };
        return null_mut();
    }
    // SAFETY: passed on to the caller.
    unsafe { HEAP.resize(start.cast(), bytes as usize) }.cast()
}
