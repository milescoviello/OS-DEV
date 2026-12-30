pub mod clock_chip;
pub mod counter;
pub mod hpet;
pub mod pit;

use core::hint::spin_loop;
use core::sync::atomic::{AtomicU64, Ordering::*};

use crate::cpu::{Registers, hardware_watch};
use crate::cpu::{is_from_ring_3, time_stamp};
use crate::input::mouse;
use crate::memory::{flush, time_page};
use crate::port::Port;
use crate::signals::timers;
use crate::start::trial;
use crate::{audio, intel, log, profile, serial, task};

pub const HZ: u64 = 100;
pub const TICK_MS: u64 = 1000 / HZ;
pub const NS_PER_MS: u64 = 1_000_000;
const TICK_NS: u64 = 1_000_000_000 / HZ;
/// QEMU's timer tells its I/O APIC twice about each level. Of a square wave that is a second tick, while a pulse is over
/// before anything takes the first one.
const PULSES: u8 = 0x34;
const CALIBRATION_TICKS: u64 = 4;
const SLOWEST_CPU_HZ: u64 = 1_000_000;
const FASTEST_CPU_HZ: u64 = 100_000_000_000;
const FRACTION_BITS: u32 = 16;

// SAFETY: this is the PC's timer channel 0, which only this module uses.
const CHANNEL_0: Port<u8> = unsafe { Port::new(0x40) };

static TICKS: AtomicU64 = AtomicU64::new(0);
static LAST_TICK_STAMP: AtomicU64 = AtomicU64::new(0);
static CYCLES_PER_TICK: AtomicU64 = AtomicU64::new(0);
static NS_PER_CYCLE: AtomicU64 = AtomicU64::new(0);
static LATEST: AtomicU64 = AtomicU64::new(0);

fn count_ticks() -> u64 {
    let Some(ns) = counter::ns() else { return TICKS.fetch_add(1, Relaxed) + 1 };
    counter::correct(ns);
    let ticks = ns / TICK_NS;
    TICKS.fetch_max(ticks, Relaxed).max(ticks)
}

unsafe extern "C" fn tick(registers: *mut Registers) {
    let ticks = count_ticks();
    LAST_TICK_STAMP.store(time_stamp(), Relaxed);
    flush::pay();
    time_page::tick(ticks);
    // SAFETY: the interrupt passes the registers of what it interrupted.
    let registers = unsafe { &*registers };
    profile::sample(registers);
    task::count_tick(TICK_MS, is_from_ring_3(registers));
    audio::tick();
    mouse::tick();
    serial::fill_port();
    task::watch_stack();
    task::sample_load();
    task::wake_sleepers();
    trial::tick(ticks * TICK_MS);
    hardware_watch::feed();
    intel::rest();
    timers::tick_alarm();
    timers::tick();
    timers::tick_limit();
    timers::tick_countdowns();
    task::tick();
}

pub fn ticks() -> u64 {
    TICKS.load(Relaxed)
}

pub fn ms() -> u64 {
    ticks() * TICK_MS
}

pub fn cycles_of_ticks(ticks: u64) -> u64 {
    ticks.saturating_mul(CYCLES_PER_TICK.load(Relaxed).max(1))
}

pub fn cycles_per_ms() -> u64 {
    CYCLES_PER_TICK.load(Relaxed) / TICK_MS
}

#[cfg(test)]
pub fn pass(ticks: u64) {
    TICKS.fetch_add(ticks, Relaxed);
}

pub fn start() {
    let [low, high] = ((pit::HZ / HZ as u32) as u16).to_le_bytes();
    pit::COMMAND.write(PULSES);
    CHANNEL_0.write(low);
    CHANNEL_0.write(high);
    crate::cpu::install_line(0, Some(tick));
}

fn is_overdue(cycles_since_tick: u64, cycles_per_tick: u64) -> bool {
    cycles_per_tick != 0 && cycles_since_tick >= cycles_per_tick
}

pub fn is_tick_overdue() -> bool {
    is_overdue(time_stamp().saturating_sub(LAST_TICK_STAMP.load(Acquire)), CYCLES_PER_TICK.load(Relaxed))
}

fn part_of_ns_per_cycle(cycles_per_tick: u64) -> u64 {
    (TICK_NS << FRACTION_BITS) / cycles_per_tick
}

fn ns_since_tick(cycles: u64, cycles_per_tick: u64, ns_per_cycle: u64) -> u64 {
    (cycles.min(cycles_per_tick - 1) * ns_per_cycle) >> FRACTION_BITS
}

fn measure() -> u64 {
    counter::ns().unwrap_or_else(measure_by_ticks)
}

/// A tick between the reads would pair one tick's count with the next one's stamp, so the reads start again then.
fn measure_by_ticks() -> u64 {
    let (cycles_per_tick, ns_per_cycle) = (CYCLES_PER_TICK.load(Acquire), NS_PER_CYCLE.load(Relaxed));
    for _ in 0..4 {
        let ticks = TICKS.load(Acquire);
        let since = time_stamp().saturating_sub(LAST_TICK_STAMP.load(Acquire));
        if TICKS.load(Acquire) == ticks {
            let fraction = if cycles_per_tick == 0 { 0 } else { ns_since_tick(since, cycles_per_tick, ns_per_cycle) };
            return ticks * TICK_NS + fraction;
        }
    }
    TICKS.load(Acquire) * TICK_NS
}

pub fn ns_of_cycles(cycles: u64) -> u64 {
    let by_ticks = || (u128::from(cycles) * u128::from(NS_PER_MS) / u128::from(cycles_per_ms().max(1))) as u64;
    counter::ns_of_cycles(cycles).unwrap_or_else(by_ticks)
}

/// The CPUs' counters differ a little, and the clock must not go back when a task moves to another CPU.
pub fn ns() -> u64 {
    let now = measure();
    now.max(LATEST.fetch_max(now, SeqCst))
}

/// The end of a wait, which `ms` would tell up to a tick too early.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Deadline(u64);

impl Deadline {
    pub fn after_ns(time: u64) -> Self {
        Self(ns().saturating_add(time))
    }

    pub fn after_ms(ms: u64) -> Self {
        Self::after_ns(ms.saturating_mul(NS_PER_MS))
    }

    pub fn at_ns(time: u64) -> Self {
        Self(time)
    }

    pub fn left_ns(self) -> u64 {
        self.0.saturating_sub(ns())
    }

    pub fn left_ms(self) -> u64 {
        self.left_ns().div_ceil(NS_PER_MS)
    }

    pub fn is_over(self) -> bool {
        self.left_ns() == 0
    }

    pub fn ns(self) -> u64 {
        self.0
    }
}

/// A virtual machine that stood still gets every tick it missed at once, which would end a wait that has just begun. The
/// CPU's counter does not jump that way.
pub fn time_limit(most_ms: u64, cycles_per_ms: u64) -> impl Fn() -> bool {
    let (clock, end): (fn() -> u64, u64) = match cycles_per_ms {
        0 => (ns, ns() + most_ms * NS_PER_MS),
        cycles => (time_stamp, time_stamp() + most_ms * cycles),
    };
    move || clock() >= end
}

/// It looks once more when the time is up, because this CPU may not have run for a while. The limit on the number of
/// looks ends the wait on a machine whose clock stands still.
pub fn poll<T>(most_ms: u64, mut look: impl FnMut() -> Option<T>) -> Option<T> {
    const MOST_LOOKS: u32 = 100_000_000;
    let is_over = time_limit(most_ms, cycles_per_ms());
    for _ in 0..MOST_LOOKS {
        let is_late = is_over();
        let found = look();
        if found.is_some() || is_late {
            return found;
        }
        flush::spin();
    }
    None
}

pub fn resolution_ns() -> u64 {
    match CYCLES_PER_TICK.load(Relaxed) {
        0 => TICK_NS,
        cycles => part_of_ns_per_cycle(cycles).div_ceil(1 << FRACTION_BITS).max(1),
    }
}

fn wait_for_tick(wanted: u64) {
    while TICKS.load(Acquire) < wanted {
        spin_loop();
    }
}

pub fn calibrate() {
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
    NS_PER_CYCLE.store(part_of_ns_per_cycle(cycles), Relaxed);
    CYCLES_PER_TICK.store(cycles, Release);
    counter::start(measure_by_ticks(), cycles, TICK_NS);
    log!(
        "[timer] TSC calibrated: {cycles} cycles/tick (~{} MHz), clock resolution now ~{}ns instead of {TICK_MS}ms",
        cycles * HZ / 1_000_000,
        resolution_ns()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_between_two_ticks_never_reaches_the_next_tick() {
        let cycles_per_tick = 25_000_000;
        let ns_per_cycle = part_of_ns_per_cycle(cycles_per_tick);
        assert_eq!(ns_since_tick(0, cycles_per_tick, ns_per_cycle), 0);
        assert_eq!(ns_since_tick(12_500_000, cycles_per_tick, ns_per_cycle), 4_999_923);
        assert!(ns_since_tick(u64::MAX, cycles_per_tick, ns_per_cycle) < TICK_NS);
    }

    #[test]
    fn a_tick_is_overdue_as_soon_as_the_clock_stands_still() {
        let (cycles_per_tick, ns_per_cycle) = (25_000_000, part_of_ns_per_cycle(25_000_000));
        let time_at = |cycles| ns_since_tick(cycles, cycles_per_tick, ns_per_cycle);
        for cycles in [cycles_per_tick - 1, cycles_per_tick, cycles_per_tick + 1, u64::MAX] {
            let stands_still = time_at(cycles) == time_at(u64::MAX) && cycles >= cycles_per_tick;
            assert_eq!(is_overdue(cycles, cycles_per_tick), stands_still, "{cycles}");
        }
        assert!(!is_overdue(u64::MAX, 0), "without a measured clock nothing is late");
    }

    #[test]
    fn ticks_that_arrive_all_at_once_do_not_end_a_wait() {
        let _turn = crate::cpu::TEST_TURN.lock();
        let is_over = time_limit(5_000, 1_000_000);
        pass(100 * HZ);
        assert!(!is_over());
    }
}
