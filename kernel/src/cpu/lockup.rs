use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};

use super::io_apic;
use crate::timer::{self, hpet};
use crate::{log, once::Once};

const EVERY_MS: u64 = 1000;
pub const MOST_S: u32 = 15;

static ALARM: Once<Option<hpet::Alarm>> = Once::new();
static IS_ON: AtomicBool = AtomicBool::new(false);
static TICKS_SEEN: AtomicU64 = AtomicU64::new(0);
static STILL_FOR_S: AtomicU32 = AtomicU32::new(0);

#[derive(PartialEq, Eq)]
pub enum Look {
    IsOff,
    Ticks,
    IsStuck,
}

/// CPUs that wait for each other with interrupts off take no tick any more. Only an interrupt that cannot be masked still
/// gets through.
pub fn watch() {
    let alarm = ALARM.get(|| {
        let alarm = hpet::Alarm::find()?;
        let input = io_apic::unused_input(alarm.reachable_inputs())?;
        IS_ON.store(true, Relaxed);
        alarm.set(EVERY_MS);
        io_apic::route_as_non_maskable(input);
        alarm.start(input);
        Some(alarm)
    });
    match alarm {
        Some(_) => log!("[ ok ] lockup watch: a restart after {MOST_S} s without a tick"),
        None => log!("[lockup] no timer can interrupt a CPU that has interrupts off, so a lockup stays"),
    }
}

fn count_still(ticks: u64) -> u32 {
    if TICKS_SEEN.swap(ticks, Relaxed) == ticks {
        STILL_FOR_S.fetch_add(1, Relaxed) + 1
    } else {
        STILL_FOR_S.store(0, Relaxed);
        0
    }
}

pub fn look() -> Look {
    if !IS_ON.load(Relaxed) {
        return Look::IsOff;
    }
    let Some(Some(alarm)) = ALARM.done() else { return Look::Ticks };
    alarm.set(EVERY_MS);
    if count_still(timer::ticks()) >= MOST_S { Look::IsStuck } else { Look::Ticks }
}

pub fn is_on() -> bool {
    IS_ON.load(Relaxed)
}

#[inline(never)]
pub fn lock_up() -> ! {
    super::interrupt::disable();
    loop {
        core::hint::spin_loop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clock_that_stands_still_counts() {
        assert_eq!([5, 5, 5, 6, 6, 7].map(count_still), [0, 1, 2, 0, 1, 0]);
    }
}
