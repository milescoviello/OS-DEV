#![crate_type = "cdylib"]

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[unsafe(no_mangle)]
pub static CALLS: AtomicUsize = AtomicUsize::new(0);

#[unsafe(no_mangle)]
pub extern "C" fn lx_target() {
    CALLS.fetch_add(1, Relaxed);
}

#[unsafe(no_mangle)]
pub static TABLE: [extern "C" fn(); 4096] = [lx_target; 4096];
