pub mod clock_chip;
mod hpet;
pub mod pit;

use core::hint::spin_loop;
use core::sync::atomic::{AtomicU64, Ordering::*};

use capi::export;

use crate::bindings::{self, registers};
use crate::cpu::{is_from_ring_3, time_stamp};
use crate::memory::{flush, time_page};
use crate::port::Port;
use crate::{log, profile, task};

pub const HZ: u64 = 100;
pub const TICK_MS: u64 = 1000 / HZ;
pub const NS_PER_MS: u64 = 1_000_000;
const TICK_NS: u64 = 1_000_000_000 / HZ;
const SQUARE_WAVE: u8 = 0x36;
const CALIBRATION_TICKS: u64 = 4;
const SLOWEST_CPU_HZ: u64 = 1_000_000;
const FASTEST_CPU_HZ: u64 = 100_000_000_000;
const FRACTION_BITS: u32 = 16;

// SAFETY: this is the PC's timer channel 0, which only this module uses.
const CHANNEL_0: Port<u8> = unsafe { Port::new(0x40) };

static TICKS: AtomicU64 = AtomicU64::new(0);
static LAST_TICK_STAMP: AtomicU64 = AtomicU64::new(0);
static CYCLES_PER_TICK: AtomicU64 = AtomicU64::new(0);
static LATEST: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" fn tick(registers: *mut registers) {
    let ticks = TICKS.fetch_add(1, Relaxed) + 1;
    LAST_TICK_STAMP.store(time_stamp(), Relaxed);
    flush::pay();
    time_page::tick(ticks);
    // SAFETY: the interrupt passes the registers of what it interrupted, and the rest are the kernel's timer hooks.
    unsafe {
        profile::sample(&*registers);
        task::count_tick(TICK_MS, is_from_ring_3(&*registers));
        bindings::audio_pump();
        task::watch_stack();
        task::wake_sleepers();
        bindings::app_alarm_tick();
        bindings::app_timer_tick();
        bindings::app_cpulimit_tick();
        task::sample_load();
        task::tick();
    }
}

pub fn ticks() -> u64 {
    TICKS.load(Relaxed)
}

pub fn ms() -> u64 {
    ticks() * TICK_MS
}

pub fn cycles_per_ms() -> u64 {
    CYCLES_PER_TICK.load(Relaxed) / TICK_MS
}

#[cfg(test)]
pub fn pass(ticks: u64) {
    TICKS.fetch_add(ticks, Relaxed);
}

fn start() {
    let [low, high] = ((pit::HZ / HZ as u32) as u16).to_le_bytes();
    pit::COMMAND.write(SQUARE_WAVE);
    CHANNEL_0.write(low);
    CHANNEL_0.write(high);
    crate::cpu::install_line(0, Some(tick));
}

fn ns_since_tick(cycles: u64, cycles_per_tick: u64) -> u64 {
    let ns_per_cycle = (TICK_NS << FRACTION_BITS) / cycles_per_tick;
    (cycles.min(cycles_per_tick - 1) * ns_per_cycle) >> FRACTION_BITS
}

/// A tick between the reads would pair one tick's count with the next one's stamp, so the reads start again then.
fn measure() -> u64 {
    let cycles_per_tick = CYCLES_PER_TICK.load(Relaxed);
    for _ in 0..4 {
        let ticks = TICKS.load(Acquire);
        let since = time_stamp().saturating_sub(LAST_TICK_STAMP.load(Acquire));
        if TICKS.load(Acquire) == ticks {
            let fraction = if cycles_per_tick == 0 { 0 } else { ns_since_tick(since, cycles_per_tick) };
            return ticks * TICK_NS + fraction;
        }
    }
    TICKS.load(Acquire) * TICK_NS
}

/// The CPUs' counters differ a little, and the clock must not go back when a task moves to another CPU.
pub fn ns() -> u64 {
    let now = measure();
    now.max(LATEST.fetch_max(now, SeqCst))
}

/// It looks once more when the time is up, because this CPU may not have run for a while. The limit on the number of
/// looks ends the wait on a machine whose clock stands still.
pub fn poll<T>(most_ms: u64, mut look: impl FnMut() -> Option<T>) -> Option<T> {
    const MOST_LOOKS: u32 = 100_000_000;
    let end = ns() + most_ms * NS_PER_MS;
    for _ in 0..MOST_LOOKS {
        let is_late = ns() >= end;
        let found = look();
        if found.is_some() || is_late {
            return found;
        }
        spin_loop();
    }
    None
}

fn resolution_ns() -> u64 {
    match CYCLES_PER_TICK.load(Relaxed) {
        0 => TICK_NS,
        cycles => ((TICK_NS << FRACTION_BITS) / cycles).div_ceil(1 << FRACTION_BITS).max(1),
    }
}

fn wait_for_tick(wanted: u64) {
    while TICKS.load(Acquire) < wanted {
        spin_loop();
    }
}

fn calibrate() {
    let first = TICKS.load(Acquire) + 1;
    wait_for_tick(first);
    let start = time_stamp();
    wait_for_tick(first + CALIBRATION_TICKS);
    let cycles = (time_stamp() - start) / CALIBRATION_TICKS;
    if cycles <= SLOWEST_CPU_HZ / HZ || cycles >= FASTEST_CPU_HZ / HZ {
        return log!(
            "[timer] TSC calibration REJECTED ({cycles} cycles/tick is outside 1MHz..100GHz): the monotonic clock \
             stays at {TICK_MS}ms granularity"
        );
    }
    CYCLES_PER_TICK.store(cycles, Relaxed);
    log!(
        "[timer] TSC calibrated: {cycles} cycles/tick (~{} MHz), clock resolution now ~{}ns instead of {TICK_MS}ms",
        cycles * HZ / 1_000_000,
        resolution_ns()
    );
}

export! {
    fn timer_init() { start() }
    fn timer_calibrate_tsc() { calibrate() }
    fn timer_ticks() -> u64 { ticks() }
    fn timer_hz() -> u32 { HZ as u32 }
    fn timer_tick_ms() -> u32 { TICK_MS as u32 }
    fn timer_ms() -> u64 { ms() }
    fn timer_ns() -> u64 { ns() }
    fn timer_res_ns() -> u64 { resolution_ns() }
    fn timer_cycles_per_ms() -> u64 { cycles_per_ms() }
    fn timer_wait(ticks: u64) { task::sleep_ms(ticks * TICK_MS) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_between_two_ticks_never_reaches_the_next_tick() {
        let cycles_per_tick = 25_000_000;
        assert_eq!(ns_since_tick(0, cycles_per_tick), 0);
        assert_eq!(ns_since_tick(12_500_000, cycles_per_tick), 4_999_923);
        assert!(ns_since_tick(u64::MAX, cycles_per_tick) < TICK_NS);
    }
}
