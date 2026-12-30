use core::ffi::c_int;
use core::sync::atomic::{AtomicI64, AtomicU32, Ordering::Relaxed};

use super::errors::*;
use super::permissions::check_can;
use super::{Arguments, calls};
use crate::native_calls::Plain;
use crate::net;
use crate::processes::capabilities::Capability::SetClock;
use crate::timer::{clock_chip, counter};

const OFFSET: u32 = 1;
const FREQUENCY: u32 = 2;
const LARGEST_ERROR: u32 = 4;
const LIKELY_ERROR: u32 = 8;
const STATUS: u32 = 16;
const TIME_CONSTANT: u32 = 32;
const LEAP_SECONDS: u32 = 128;
const JUMP: u32 = 256;
const IN_US: u32 = 0x1000;
const IN_NS: u32 = 0x2000;
const TICK: u32 = 0x4000;
const ONCE: u32 = 0x8001;
const ONCE_TO_READ: u32 = 0xA001;

const NOT_RIGHT: i32 = 0x40;
const COUNTS_NS: i32 = 0x2000;
const ONLY_READ: i32 = 0xFF00;
const USUAL_TICK: i64 = 10_000;
const PPB_PER_TICK_US: i64 = 100_000;
const NS_PER_SECOND: i64 = 1_000_000_000;

#[repr(C)]
#[derive(Clone, Copy)]
struct Timex {
    modes: u32,
    unused: u32,
    offset: i64,
    frequency: i64,
    largest_error: i64,
    likely_error: i64,
    status: i32,
    unused_too: u32,
    constant: i64,
    precision: i64,
    tolerance: i64,
    time: [i64; 2],
    tick: i64,
    of_pulses: [i64; 8],
    leap_seconds: i32,
    unused_at_the_end: [u32; 11],
}

// SAFETY: only numbers, without space between them.
unsafe impl Plain for Timex {}

static STATUS_NOW: AtomicU32 = AtomicU32::new(NOT_RIGHT as u32);
static TICK_NOW: AtomicI64 = AtomicI64::new(USUAL_TICK);
static FREQUENCY_NOW: AtomicI64 = AtomicI64::new(0);
static LARGEST_ERROR_NOW: AtomicI64 = AtomicI64::new(16_000_000);
static LIKELY_ERROR_NOW: AtomicI64 = AtomicI64::new(16_000_000);
static CONSTANT_NOW: AtomicI64 = AtomicI64::new(2);
static LEAP_SECONDS_NOW: AtomicI64 = AtomicI64::new(0);

const MOST_FREQUENCY: i64 = 500 << 16;

const fn ppb(tick: i64, frequency: i64) -> i64 {
    (tick - USUAL_TICK) * PPB_PER_TICK_US + ((frequency * 1000) >> 16)
}

fn jump(wanted: &Timex) -> Result<(), Errno> {
    let [seconds, part] = wanted.time;
    let (most, ns_each) = if wanted.modes & IN_NS != 0 { (NS_PER_SECOND, 1) } else { (1_000_000, 1000) };
    if !(0..most).contains(&part) {
        return Err(EINVAL);
    }
    let ahead = seconds.checked_mul(NS_PER_SECOND).and_then(|ns| ns.checked_add(part * ns_each)).ok_or(EINVAL)?;
    clock_chip::set_ns(clock_chip::ns().checked_add_signed(ahead).ok_or(EINVAL)?);
    Ok(())
}

fn change(wanted: &Timex) -> Result<(), Errno> {
    let has = |mode: u32| wanted.modes & mode != 0;
    if has(TICK) && !(USUAL_TICK * 9 / 10..=USUAL_TICK * 11 / 10).contains(&wanted.tick) {
        return Err(EINVAL);
    }
    net::clock::leave_to_programs();
    if has(JUMP) {
        jump(wanted)?;
    }
    if has(STATUS) {
        let kept = STATUS_NOW.load(Relaxed) & ONLY_READ as u32;
        STATUS_NOW.store(kept | wanted.status as u32 & !(ONLY_READ as u32), Relaxed);
    }
    if has(IN_NS) {
        STATUS_NOW.fetch_or(COUNTS_NS as u32, Relaxed);
    }
    if has(IN_US) {
        STATUS_NOW.fetch_and(!(COUNTS_NS as u32), Relaxed);
    }
    let values = [
        (LARGEST_ERROR, wanted.largest_error, &LARGEST_ERROR_NOW),
        (LIKELY_ERROR, wanted.likely_error, &LIKELY_ERROR_NOW),
        (TIME_CONSTANT, wanted.constant.clamp(0, 10), &CONSTANT_NOW),
        (FREQUENCY, wanted.frequency.clamp(-MOST_FREQUENCY, MOST_FREQUENCY), &FREQUENCY_NOW),
        (TICK, wanted.tick, &TICK_NOW),
    ];
    values.iter().filter(|(mode, ..)| has(*mode)).for_each(|(_, value, now)| now.store(*value, Relaxed));
    if has(LEAP_SECONDS) && (0..=1000).contains(&wanted.constant) {
        LEAP_SECONDS_NOW.store(wanted.constant, Relaxed);
    }
    counter::set_ppb(ppb(TICK_NOW.load(Relaxed), FREQUENCY_NOW.load(Relaxed))).ok_or(EOPNOTSUPP)?;
    if has(OFFSET) {
        let counts_ns = STATUS_NOW.load(Relaxed) & COUNTS_NS as u32 != 0;
        let ahead = if counts_ns { wanted.offset } else { wanted.offset.saturating_mul(1000) };
        counter::go_ahead_slowly(ahead.clamp(-NS_PER_SECOND / 2, NS_PER_SECOND / 2)).ok_or(EOPNOTSUPP)?;
    }
    Ok(())
}

fn adjust(a: &Arguments, at: usize) -> Result<c_int, Errno> {
    const RIGHT: c_int = 0;
    const WRONG: c_int = 5;
    let mut timex = a.read::<Timex>(at)?;
    if !matches!(timex.modes, 0 | ONCE_TO_READ) {
        check_can(a.process()?, SetClock)?;
    }
    let mut left = counter::slowly_ahead_ns();
    match timex.modes {
        ONCE_TO_READ => {}
        ONCE => {
            net::clock::leave_to_programs();
            left = counter::go_ahead_slowly(timex.offset.saturating_mul(1000)).ok_or(EOPNOTSUPP)?;
        }
        _ if timex.modes & ONCE & !OFFSET != 0 => return Err(EINVAL),
        0 => {}
        _ => {
            change(&timex)?;
            left = counter::slowly_ahead_ns();
        }
    }
    let status = STATUS_NOW.load(Relaxed).cast_signed();
    let counts_ns = status & COUNTS_NS != 0 && !matches!(timex.modes, ONCE | ONCE_TO_READ);
    let ns = clock_chip::ns().cast_signed();
    let part = ns % NS_PER_SECOND;
    timex = Timex {
        offset: if counts_ns { left } else { left / 1000 },
        frequency: FREQUENCY_NOW.load(Relaxed),
        largest_error: LARGEST_ERROR_NOW.load(Relaxed),
        likely_error: LIKELY_ERROR_NOW.load(Relaxed),
        status,
        constant: CONSTANT_NOW.load(Relaxed),
        precision: 1,
        tolerance: MOST_FREQUENCY,
        time: [ns / NS_PER_SECOND, if counts_ns { part } else { part / 1000 }],
        tick: TICK_NOW.load(Relaxed),
        of_pulses: [0; 8],
        leap_seconds: LEAP_SECONDS_NOW.load(Relaxed) as i32,
        ..timex
    };
    a.write(at, timex)?;
    Ok(if status & NOT_RIGHT != 0 { WRONG } else { RIGHT })
}

fn adjust_one(a: &Arguments) -> Result<c_int, Errno> {
    match a.int(0) {
        0 => adjust(a, 1),
        1..=11 => Err(EOPNOTSUPP),
        _ => Err(EINVAL),
    }
}

calls! {
    adjtimex 159 |a| => adjust(a, 0)?;
    clock_adjtime 305 |a| => adjust_one(a)?;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_comes_from_two_numbers() {
        assert_eq!(size_of::<Timex>(), 208);
        assert_eq!(ppb(USUAL_TICK, 0), 0);
        assert_eq!(ppb(USUAL_TICK + 1, 0), 100_000);
        assert_eq!(ppb(USUAL_TICK - 1, 65_536), -99_000);
    }
}
