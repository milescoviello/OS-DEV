//! The CPU's own counter as the clock, because ticks come late while interrupts are off or a virtual machine has no CPU.
//! The rate from the start was off by 10% on a busy host, so the HPET corrects it over ever longer times.

use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::*, fence};

use super::hpet::{self, Look};
use crate::cpu::{is_counter_steady, time_stamp};
use crate::lock::Lock;
use crate::log;

const RATE_BITS: u32 = 32;
const NS_PER_SECOND: u64 = 1_000_000_000;

struct Line {
    changes: AtomicU32,
    cycles: AtomicU64,
    ns: AtomicU64,
    ns_per_cycle: AtomicU64,
}

static LINE: Line = Line::new();
/// Of the counter itself, without what programs and the network change.
static RATE: AtomicU64 = AtomicU64::new(0);
static PPB: AtomicI64 = AtomicI64::new(0);
static APPLIED_PPB: AtomicI64 = AtomicI64::new(0);
static SLOW_CHANGE: Lock<SlowChange> = Lock::new(SlowChange { ppb: 0, end_ns: 0 });
static NEXT_LOOK_NS: AtomicU64 = AtomicU64::new(NS_PER_SECOND);
static IS_CORRECTED: AtomicBool = AtomicBool::new(false);
static FIRST_LOOK: Lock<Option<Look>> = Lock::new(None);

fn ns_of(cycles: u64, ns_per_cycle: u64) -> u64 {
    ((u128::from(cycles) * u128::from(ns_per_cycle)) >> RATE_BITS) as u64
}

fn rate(ns: u64, cycles: u64) -> Option<u64> {
    u64::try_from((u128::from(ns) << RATE_BITS).checked_div(cycles.into())?).ok()
}

struct SlowChange {
    ppb: i64,
    end_ns: u64,
}

impl SlowChange {
    /// As fast as on Linux, which programs that measure short times do not notice.
    const PPB: u64 = 500_000;

    fn new(ahead_ns: i64, now_ns: u64) -> Self {
        let ns = ahead_ns.unsigned_abs().saturating_mul(1_000_000_000 / Self::PPB);
        Self { ppb: Self::PPB.cast_signed() * ahead_ns.signum(), end_ns: now_ns.saturating_add(ns) }
    }

    fn at(&self, now_ns: u64) -> i64 {
        if now_ns < self.end_ns { self.ppb } else { 0 }
    }

    fn left_ns(&self, now_ns: u64) -> i64 {
        let left = i128::from(self.end_ns.saturating_sub(now_ns)) * i128::from(self.ppb) / 1_000_000_000;
        left as i64
    }
}

fn changed_by(rate: u64, ppb: i64) -> u64 {
    let change = i128::from(rate) * i128::from(ppb) / 1_000_000_000;
    rate.saturating_add_signed(change as i64)
}

impl Line {
    const fn new() -> Self {
        Self {
            changes: AtomicU32::new(0),
            cycles: AtomicU64::new(0),
            ns: AtomicU64::new(0),
            ns_per_cycle: AtomicU64::new(0),
        }
    }

    fn at(&self, cycles: u64) -> Option<u64> {
        loop {
            let before = self.changes.load(Acquire);
            let start = self.cycles.load(Relaxed);
            let (ns, ns_per_cycle) = (self.ns.load(Relaxed), self.ns_per_cycle.load(Relaxed));
            fence(Acquire);
            if before.is_multiple_of(2) && self.changes.load(Relaxed) == before {
                return (ns_per_cycle != 0).then(|| ns + ns_of(cycles.saturating_sub(start), ns_per_cycle));
            }
            core::hint::spin_loop();
        }
    }

    /// Only for the tick, which one CPU has.
    fn bend(&self, cycles: u64, ns: u64, ns_per_cycle: u64) {
        self.changes.fetch_add(1, Relaxed);
        fence(Release);
        self.cycles.store(cycles, Relaxed);
        self.ns.store(ns, Relaxed);
        self.ns_per_cycle.store(ns_per_cycle, Relaxed);
        self.changes.fetch_add(1, Release);
    }
}

pub fn start(ns: u64, cycles: u64, ns_of_cycles: u64) {
    if is_counter_steady()
        && let Some(rate) = rate(ns_of_cycles, cycles)
    {
        RATE.store(rate, Relaxed);
        LINE.bend(time_stamp(), ns, rate);
    }
}

pub fn ns() -> Option<u64> {
    LINE.at(time_stamp())
}

pub fn set_ppb(ppb: i64) -> Option<()> {
    const MOST: i64 = 101_000_000;
    ns()?;
    PPB.store(ppb.clamp(-MOST, MOST), Relaxed);
    Some(())
}

pub fn go_ahead_slowly(ahead_ns: i64) -> Option<i64> {
    let now = ns()?;
    let before = core::mem::replace(&mut *SLOW_CHANGE.lock(), SlowChange::new(ahead_ns, now));
    Some(before.left_ns(now))
}

pub fn slowly_ahead_ns() -> i64 {
    ns().map_or(0, |now| SLOW_CHANGE.lock().left_ns(now))
}

fn bend_to(ns_per_cycle: u64, ppb: i64) {
    let cycles = time_stamp();
    if let Some(ns) = LINE.at(cycles) {
        LINE.bend(cycles, ns, changed_by(ns_per_cycle, ppb));
        APPLIED_PPB.store(ppb, Relaxed);
    }
}

pub fn ns_of_cycles(cycles: u64) -> Option<u64> {
    let ns_per_cycle = LINE.ns_per_cycle.load(Relaxed);
    (ns_per_cycle != 0).then(|| ns_of(cycles, ns_per_cycle))
}

/// A look at the HPET takes a while in a virtual machine, so it counts only when that is short against the time since
/// the first one.
fn corrected(first: &Look, now: &Look, before: u64, most_ppm: u64) -> Option<u64> {
    const PARTS: u64 = 100_000;
    let (cycles, ns) = (now.cycles.checked_sub(first.cycles)?, now.ns_since(first));
    let is_exact = (first.width + now.width).saturating_mul(PARTS) <= cycles;
    let new = rate(ns, cycles).filter(|_| is_exact)?;
    (new.abs_diff(before) <= before / 1_000_000 * most_ppm).then_some(new)
}

pub fn correct(now_ns: u64) {
    let ppb = PPB.load(Relaxed) + SLOW_CHANGE.lock().at(now_ns);
    if ppb != APPLIED_PPB.load(Relaxed) {
        bend_to(RATE.load(Relaxed), ppb);
    }
    if now_ns < NEXT_LOOK_NS.load(Relaxed) {
        return;
    }
    NEXT_LOOK_NS.store(now_ns + NS_PER_SECOND, Relaxed);
    let before = RATE.load(Relaxed);
    let Some(now) = Look::now().filter(|_| before != 0) else { return };
    let mut first = FIRST_LOOK.lock();
    let Some(start) = first.as_ref() else {
        *first = Some(now);
        return;
    };
    let passed = now.ns_since(start);
    let is_first = !IS_CORRECTED.load(Relaxed);
    if let Some(new) = corrected(start, &now, before, if is_first { 200_000 } else { 1000 }) {
        if !IS_CORRECTED.swap(true, Relaxed) {
            log!("[timer] the HPET corrects the CPU's counter by {} ppm", ppm(before, new));
        }
        RATE.store(new, Relaxed);
        bend_to(new, ppb);
        NEXT_LOOK_NS.store(now_ns + passed.min(hpet::longest_ns() / 4), Relaxed);
    }
    if passed > hpet::longest_ns() / 2 {
        *first = Some(now);
    }
}

fn ppm(before: u64, new: u64) -> i64 {
    (i128::from(new) - i128::from(before)).wrapping_mul(1_000_000).checked_div(before.into()).unwrap_or(0) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    const GHZ_2: u64 = 1 << (RATE_BITS - 1);

    #[test]
    fn a_new_rate_does_not_move_the_time() {
        let line = Line::new();
        assert_eq!(line.at(5), None);
        line.bend(1000, 7000, GHZ_2);
        assert_eq!([0, 1000, 3000].map(|cycles| line.at(cycles)), [Some(7000), Some(7000), Some(8000)]);
        line.bend(3000, 8000, GHZ_2 / 2);
        assert_eq!([3000, 7000].map(|cycles| line.at(cycles)), [Some(8000), Some(9000)]);
        assert_eq!(line.at(3000 + (1 << 60)), Some(8000 + (1 << 58)));
    }

    #[test]
    fn a_slow_change_ends_when_it_is_done() {
        for ahead in [50_000_000, -50_000_000] {
            let change = SlowChange::new(ahead, 1000);
            assert_eq!(change.end_ns, 1000 + 100 * NS_PER_SECOND);
            assert_eq!((change.left_ns(1000), change.left_ns(1000 + 50 * NS_PER_SECOND)), (ahead, ahead / 2));
            assert_eq!((change.at(1000), change.at(change.end_ns)), (500_000 * ahead.signum(), 0));
            assert_eq!(
                changed_by(GHZ_2, change.ppb),
                GHZ_2.saturating_add_signed(GHZ_2 as i64 / 2000 * ahead.signum())
            );
        }
    }

    #[test]
    fn only_an_exact_look_changes_the_rate() {
        let look = |seconds: u64, cycles: u64, width: u64| Look::made_up(seconds * NS_PER_SECOND, cycles, width);
        let first = look(0, 0, 2000);
        let second = |cycles: u64, width: u64| corrected(&first, &look(1, cycles, width), GHZ_2, 1000);
        assert_eq!(second(2_000_000_000, 2000), Some(GHZ_2));
        assert_eq!(second(2_000_020_000, 2000), rate(NS_PER_SECOND, 2_000_020_000));
        assert_eq!(second(2_000_000_000, 100_000), None, "it took 50 us");
        assert_eq!(second(3_000_000_000, 2000), None, "the machine stood still");
        assert_eq!((ppm(GHZ_2, GHZ_2), ppm(1_000_000, 999_990)), (0, -10));
    }
}
