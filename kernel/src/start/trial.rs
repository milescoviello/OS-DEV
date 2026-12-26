use core::sync::atomic::{AtomicU64, Ordering::*};

use crate::{acpi, log, timer};

pub const OPTION: &[u8] = b"trial=";
const NONE: u64 = 0;

static ENDS_AT_MS: AtomicU64 = AtomicU64::new(NONE);

/// Nobody may be near the machine. When a new kernel cannot be reached, the restart brings back the one that the boot
/// loader starts.
pub fn begin(seconds: u64) {
    ENDS_AT_MS.store(seconds.saturating_mul(1000), Relaxed);
    log!("[trial] restarting in {seconds} s, unless someone keeps this kernel");
}

/// A program that proves again and again that the machine works moves the end each time.
pub fn restart_in(seconds: u64) {
    let end = timer::ms().saturating_add(seconds.saturating_mul(1000));
    if ENDS_AT_MS.swap(end, Relaxed) == NONE {
        log!("[trial] restarting in {seconds} s, unless a program moves the end");
    }
}

pub fn tick(ms: u64) {
    let end = ENDS_AT_MS.load(Relaxed);
    if end != NONE && ms >= end {
        acpi::restart_now();
    }
}

pub fn seconds_left() -> Option<u64> {
    let end = ENDS_AT_MS.load(Relaxed);
    (end != NONE).then(|| end.saturating_sub(timer::ms()) / 1000)
}

pub fn keep() -> bool {
    ENDS_AT_MS.swap(NONE, Relaxed) != NONE
}
