use core::ffi::c_void;

use crate::bindings::sys_exit;

const EXIT_PANIC: i32 = 101;

pub fn exit_after_panic() -> ! {
    loop {
        // SAFETY: takes a plain number and does not return.
        unsafe { sys_exit(EXIT_PANIC) }
    }
}

// The two unwinding symbols are only named: with panic = "abort" nothing unwinds.
#[unsafe(no_mangle)]
extern "C" fn rust_eh_personality() {}

#[unsafe(no_mangle)]
extern "C" fn _Unwind_Resume() -> ! {
    exit_after_panic()
}

/// # Safety
/// `a` and `b` point to `len` readable bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn bcmp(a: *const c_void, b: *const c_void, len: usize) -> i32 {
    // Comparing slices here would call this function again.
    // SAFETY: every index is below `len`.
    i32::from((0..len).any(|i| unsafe { *a.cast::<u8>().add(i) != *b.cast::<u8>().add(i) }))
}
