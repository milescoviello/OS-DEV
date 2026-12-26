use core::sync::atomic::{AtomicU64, Ordering::*};

use crate::{acpi, log};

pub const OPTION: &[u8] = b"trial=";
const NONE: u64 = 0;

static ENDS_AT_MS: AtomicU64 = AtomicU64::new(NONE);

/// Nobody may be near the machine. When a new kernel cannot be reached, the restart brings back the one that the boot
/// loader starts.
pub fn begin(seconds: u64) {
    ENDS_AT_MS.store(seconds.saturating_mul(1000), Relaxed);
    log!("[trial] restarting in {seconds} s, unless someone keeps this kernel");
}

pub fn tick(ms: u64) {
    let end = ENDS_AT_MS.load(Relaxed);
    if end != NONE && ms >= end {
        acpi::restart_now();
    }
}

pub fn keep() -> bool {
    ENDS_AT_MS.swap(NONE, Relaxed) != NONE
}
