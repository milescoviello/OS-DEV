#![no_std]

use core::ffi::{c_int, c_ulong};
use core::sync::atomic::{AtomicI32, Ordering::Relaxed};

unsafe extern "C" {
    fn timer_ms() -> c_ulong;
}

static STATE: AtomicI32 = AtomicI32::new(41);

#[unsafe(no_mangle)]
extern "C" fn mod_init() -> c_int {
    // SAFETY: only reads the kernel's clock.
    if unsafe { timer_ms() } > 0 { STATE.load(Relaxed) + 1 } else { -1 }
}

#[unsafe(no_mangle)]
extern "C" fn mod_exit() -> c_int {
    STATE.store(0, Relaxed);
    0
}
