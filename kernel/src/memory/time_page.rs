use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::*};

use capi::export;

use super::frames::{self, Frame};
use super::tables::{ADDRESS, NO_EXECUTE, USER, map, translate};
use super::window;
use crate::once::Once;
use crate::timer::{self, clock_chip};

const PROGRAM_ADDRESS: u64 = 0x8000_0000;
const NS_PER_TICK: u64 = 1_000_000_000 / timer::HZ;

/// Programs read this page while the timer writes it. They read again when `changes` is odd or moved meanwhile.
#[repr(C)]
struct Clock {
    changes: AtomicU32,
    hz: AtomicU32,
    ticks: AtomicU64,
    ns_since_start: AtomicU64,
    seconds_since_1970: AtomicU64,
    ns_in_second: AtomicU32,
}

static FRAME: Once<Option<u64>> = Once::new();
static START_SECONDS: AtomicU64 = AtomicU64::new(0);
static START_TICKS: AtomicU64 = AtomicU64::new(0);

fn new_page() -> Option<u64> {
    let frame = Frame::zeroed()?.into_address();
    frames::share(frame);
    clock(frame).hz.store(timer::HZ as u32, Relaxed);
    set_time(clock_chip::seconds().into());
    Some(frame)
}

fn clock(frame: u64) -> &'static Clock {
    // SAFETY: the frame holds nothing but this structure and is never given back.
    unsafe { &*window(frame) }
}

fn set_time(seconds: u64) {
    START_SECONDS.store(seconds, Relaxed);
    START_TICKS.store(timer::ticks(), Relaxed);
}

pub fn tick(ticks: u64) {
    let Some(Some(frame)) = FRAME.done() else { return };
    let clock = clock(*frame);
    let since_start = ticks.wrapping_sub(START_TICKS.load(Relaxed));
    clock.changes.fetch_add(1, Release);
    clock.ticks.store(ticks, Release);
    clock.ns_since_start.store(ticks * NS_PER_TICK, Release);
    clock.seconds_since_1970.store(START_SECONDS.load(Relaxed) + since_start / timer::HZ, Release);
    clock.ns_in_second.store((since_start % timer::HZ * NS_PER_TICK) as u32, Release);
    clock.changes.fetch_add(1, Release);
}

pub fn map_into(space: u64) -> Option<()> {
    let space = space & ADDRESS;
    let Some(Some(frame)) = FRAME.done() else { return Some(()) };
    translate(space, PROGRAM_ADDRESS).is_none().then_some(())?;
    map(space, PROGRAM_ADDRESS, *frame, USER | NO_EXECUTE)?;
    frames::share(*frame);
    Some(())
}

export! {
    fn vdso_init() {
        FRAME.get(new_page);
        tick(timer::ticks());
    }
    fn vdso_set_realtime(seconds: u64) { set_time(seconds) }
    fn vdso_tick(ticks: u64) { tick(ticks) }
}
