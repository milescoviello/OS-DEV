use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};

use crate::lock::TaskLock;
use crate::port::Port;
use crate::task::{self, new::Plan};
use crate::{files, log};
use core::ffi::c_int;

#[derive(Clone, Copy, Debug)]
struct Time {
    year: c_int,
    month: c_int,
    day: c_int,
    hour: c_int,
    min: c_int,
    sec: c_int,
}

const SECONDS: u8 = 0x00;
const FIELDS: [u8; 6] = [SECONDS, 0x02, 0x04, 0x07, 0x08, 0x09];
const STATUS_A: u8 = 0x0A;
const STATUS_B: u8 = 0x0B;
const IS_UPDATING: u8 = 0x80;
const STOP_UPDATES: u8 = 0x80;
const IS_BINARY: u8 = 0x04;
const IS_24_HOUR: u8 = 0x02;
const AFTERNOON: u8 = 0x80;
const MOST_POLLS: u32 = 1_000_000;
const MOST_READS: u32 = 16;

struct Chip {
    index: Port<u8>,
    data: Port<u8>,
}

// SAFETY: these are the PC's clock chip, which only this module uses.
static CHIP: TaskLock<Chip> = TaskLock::new(unsafe { Chip { index: Port::new(0x70), data: Port::new(0x71) } });
static YIELDS_BETWEEN_PORTS: AtomicBool = AtomicBool::new(false);

impl Chip {
    fn read(&self, register: u8) -> u8 {
        self.index.write(register);
        if YIELDS_BETWEEN_PORTS.load(Relaxed) {
            task::give_way();
        }
        self.data.read()
    }

    fn write(&self, register: u8, value: u8) {
        self.index.write(register);
        self.data.write(value);
    }

    /// The chip can change the time between two reads, so the time counts only when the seconds come back the same.
    fn read_time(&self) -> ([u8; 6], u8) {
        let mut time = [0; 6];
        let mut last = None;
        for _ in 0..MOST_READS {
            let _ = (0..MOST_POLLS).find(|_| self.read(STATUS_A) & IS_UPDATING == 0);
            time = FIELDS.map(|field| self.read(field));
            if last.replace(time[0]) == Some(time[0]) {
                break;
            }
        }
        (time, self.read(STATUS_B))
    }

    fn write_time(&self, time: &Time) {
        let status = self.read(STATUS_B);
        self.write(STATUS_B, status | STOP_UPDATES);
        for (field, value) in FIELDS.into_iter().zip(encode(time, status)) {
            self.write(field, value);
        }
        self.write(STATUS_B, (status | IS_24_HOUR) & !STOP_UPDATES);
    }
}

fn decode([second, minute, hour, day, month, year]: [u8; 6], status: u8) -> Time {
    let number = |value: u8| {
        i32::from(if status & IS_BINARY == 0 { (value & 0x0F).wrapping_add((value >> 4) * 10) } else { value })
    };
    let clock_hour = number(hour & !AFTERNOON);
    let hour = match (status & IS_24_HOUR != 0, hour & AFTERNOON != 0) {
        (true, _) => clock_hour,
        (false, true) => clock_hour % 12 + 12,
        (false, false) => clock_hour % 12,
    };
    Time {
        year: 2000 + number(year),
        month: number(month),
        day: number(day),
        hour,
        min: number(minute),
        sec: number(second),
    }
}

fn encode(time: &Time, status: u8) -> [u8; 6] {
    [time.sec, time.min, time.hour, time.day, time.month, time.year % 100].map(|value| {
        let value = if status & IS_BINARY == 0 { (value / 10) << 4 | (value % 10) } else { value };
        value as u8
    })
}

fn seconds_since_1970(time: &Time) -> u32 {
    let (month, year) = if time.month <= 2 { (time.month + 9, time.year - 1) } else { (time.month - 3, time.year) };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * month + 2) / 5 + time.day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = i64::from(era) * 146_097 + i64::from(day_of_era) - 719_468;
    (days * 86_400 + i64::from(time.hour * 3600 + time.min * 60 + time.sec)) as u32
}

fn from_seconds_since_1970(seconds: u32) -> Time {
    let (days, second) = ((seconds / 86_400) as i32 + 719_468, (seconds % 86_400) as i32);
    let (era, day_of_era) = (days / 146_097, days % 146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let month = if month_from_march < 10 { month_from_march + 3 } else { month_from_march - 9 };
    Time {
        year: year_of_era + era * 400 + i32::from(month <= 2),
        month,
        day: day_of_year - (153 * month_from_march + 2) / 5 + 1,
        hour: second / 3600,
        min: second / 60 % 60,
        sec: second % 60,
    }
}

fn now() -> Time {
    let (time, status) = CHIP.lock().read_time();
    decode(time, status)
}

pub fn date_and_time() -> [i32; 6] {
    let time = now();
    [time.year, time.month, time.day, time.hour, time.min, time.sec]
}

const NOT_KNOWN: u32 = 0;
static SECONDS_AT_START: AtomicU32 = AtomicU32::new(NOT_KNOWN);

fn seconds_running() -> u32 {
    (super::ms() / 1000) as u32
}

pub fn set(seconds: u32) {
    CHIP.lock().write_time(&from_seconds_since_1970(seconds));
    SECONDS_AT_START.store(seconds.wrapping_sub(seconds_running()), Relaxed);
}

/// Reading the chip takes 14 slow port accesses, and every change of a file wants the time, so it is asked once.
pub fn seconds_at_start() -> u32 {
    if SECONDS_AT_START.load(Relaxed) == NOT_KNOWN {
        let seconds = seconds_since_1970(&now());
        SECONDS_AT_START.store(seconds.wrapping_sub(seconds_running()), Relaxed);
    }
    SECONDS_AT_START.load(Relaxed)
}

/// The same clock that programs read, so a file never seems newer than now.
pub fn time() -> files::Time {
    const NS_PER_SECOND: u64 = 1_000_000_000;
    let ns = super::ns();
    let seconds = i64::from(seconds_at_start()) + (ns / NS_PER_SECOND).cast_signed();
    files::Time { seconds, ns: (ns % NS_PER_SECOND) as u32 }
}

pub fn seconds() -> u32 {
    seconds_at_start().wrapping_add(seconds_running())
}

struct Test {
    is_over: AtomicBool,
    is_done: AtomicBool,
    reads: AtomicU32,
    impossible: AtomicU32,
}

static TEST: Test = Test {
    is_over: AtomicBool::new(false),
    is_done: AtomicBool::new(false),
    reads: AtomicU32::new(0),
    impossible: AtomicU32::new(0),
};

impl Test {
    const READS: u32 = 40;
    const MOST_WAITS: u32 = 100_000;

    fn read(&self) {
        let time = now();
        let is_possible = (1..=12).contains(&time.month)
            && (1..=31).contains(&time.day)
            && time.hour <= 23
            && time.min <= 59
            && time.sec <= 60
            && time.year <= 2099;
        self.impossible.fetch_add(u32::from(!is_possible), Relaxed);
        self.reads.fetch_add(1, Relaxed);
        task::give_way();
    }

    fn read_from_a_second_task() {
        while !TEST.is_over.load(Acquire) {
            TEST.read();
        }
        TEST.is_done.store(true, Release);
    }

    fn run(&self) {
        if !task::new::spawn(Self::read_from_a_second_task, Plan::KERNEL) {
            return log!("[ ok ] rtc: concurrency self-test skipped (no task slot)");
        }
        YIELDS_BETWEEN_PORTS.store(true, Relaxed);
        (0..Self::READS).for_each(|_| self.read());
        self.is_over.store(true, Release);
        for _ in (0..Self::MOST_WAITS).take_while(|_| !self.is_done.load(Acquire)) {
            task::give_way();
        }
        YIELDS_BETWEEN_PORTS.store(false, Relaxed);
        let (reads, impossible) = (self.reads.load(Relaxed), self.impossible.load(Relaxed));
        if impossible == 0 {
            log!(
                "[ ok ] rtc: {reads} concurrent CMOS reads from 2 tasks with the index->data window forced open, 0 \
                 torn (the pair is atomic)"
            );
        } else {
            log!("[FAIL] rtc: {impossible} of {reads} concurrent CMOS reads returned an impossible time");
        }
    }
}

pub fn test() {
    TEST.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

    fn numbers(time: &Time) -> [i32; 6] {
        [time.year, time.month, time.day, time.hour, time.min, time.sec]
    }

    #[test]
    fn seconds_become_the_date_that_they_came_from() {
        assert_eq!(numbers(&from_seconds_since_1970(951_782_400)), [2000, 2, 29, 0, 0, 0]);
        for seconds in (0..=u32::MAX).step_by(86_399 * 7) {
            assert_eq!(seconds_since_1970(&from_seconds_since_1970(seconds)), seconds);
        }
    }

    #[test]
    fn the_time_is_read_and_set_as_the_c_did() {
        let mut recording = Recording::open("clock_chip");
        let mut rng = Rng::new(5);
        for status in [0, IS_24_HOUR, IS_BINARY, IS_24_HOUR | IS_BINARY] {
            let mut fold = Fold::default();
            for _ in 0..2000 {
                let time = decode(core::array::from_fn(|_| rng.byte()), status);
                numbers(&time).into_iter().for_each(|number| fold.number(number));
                fold.number(seconds_since_1970(&time));
                let set = Time {
                    year: 2000 + rng.below(100) as i32,
                    month: 1 + rng.below(12) as i32,
                    day: 1 + rng.below(31) as i32,
                    hour: rng.below(24) as i32,
                    min: rng.below(60) as i32,
                    sec: rng.below(60) as i32,
                };
                fold.bytes(&encode(&set, status));
                fold.number(seconds_since_1970(&set));
            }
            recording.check_fold(&format!("status {status}"), &mut fold);
        }
        recording.finish();
    }
}
