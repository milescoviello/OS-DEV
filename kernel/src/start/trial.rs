use core::sync::atomic::{AtomicU64, Ordering::*};

use crate::console::last_log;
use crate::once::Once;
use crate::task::{self, new::Plan};
use crate::{acpi, log, serial, storage, timer};

pub const OPTION: &[u8] = b"trial=";
const NONE: u64 = 0;
/// For the task to write everything to the disks first. The tick restarts a machine where that never ends.
const TIME_TO_STOP_MS: u64 = 20_000;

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
    watch();
}

pub fn watch() {
    const STACK_SIZE: u64 = 64 << 10;
    static IS_WATCHED: Once<bool> = Once::new();
    if ENDS_AT_MS.load(Relaxed) != NONE {
        IS_WATCHED.get(|| task::new::spawn(restart_at_the_end, Plan { stack_size: STACK_SIZE, ..Plan::KERNEL }));
    }
}

fn restart_at_the_end() {
    const LOOK_EVERY_MS: u64 = 5000;
    loop {
        let end = ENDS_AT_MS.load(Relaxed);
        let left = end.saturating_sub(timer::ms());
        if end != NONE && left == 0 {
            let _still = storage::stop();
            give_up();
        }
        task::sleep_ms(if end == NONE { LOOK_EVERY_MS } else { left.min(LOOK_EVERY_MS) });
    }
}

fn give_up() -> ! {
    let has_before = last_log::has_given_up_before();
    if has_before {
        log!("[trial] nobody could use the kernel before this one either: a restart with the power cut");
    } else {
        log!("[trial] nobody kept this kernel: a restart");
    }
    last_log::give_up();
    serial::send_all_now();
    if has_before { acpi::restart_with_power_cut() } else { acpi::restart_now() }
}

pub fn tick(ms: u64) {
    let end = ENDS_AT_MS.load(Relaxed);
    if end != NONE && ms >= end.saturating_add(TIME_TO_STOP_MS) {
        give_up();
    }
}

pub fn seconds_left() -> Option<u64> {
    let end = ENDS_AT_MS.load(Relaxed);
    (end != NONE).then(|| end.saturating_sub(timer::ms()) / 1000)
}

pub fn keep() -> bool {
    ENDS_AT_MS.swap(NONE, Relaxed) != NONE
}
