use crate::bindings::{SYS_sleep, SYS_time, SYS_uptime_ms};
use crate::calls::{ask, call};

pub fn uptime_ms() -> u64 {
    ask(SYS_uptime_ms, []).cast_unsigned()
}

pub fn sleep_ms(ms: u32) {
    ask(SYS_sleep, [ms.into()]);
}

pub fn sleep_until_frame_ends(start_ms: u64, frame_ms: u64) {
    let used = uptime_ms() - start_ms;
    if used < frame_ms {
        sleep_ms((frame_ms - used) as u32);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Date {
    pub year: i32,
    pub month: i32,
    pub day: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Time {
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}

fn numbers(text: &[u8]) -> impl Iterator<Item = i32> {
    let digit = |byte: &u8| i32::from(byte.wrapping_sub(b'0'));
    text.split(|byte| !byte.is_ascii_digit())
        .filter(|text| !text.is_empty())
        .map(move |text| text.iter().map(digit).fold(0, |number, digit| number * 10 + digit))
}

pub fn text(room: &mut [u8; 24]) -> &[u8] {
    // SAFETY: the kernel writes at most `room.len()` bytes there.
    let len = unsafe { call(SYS_time, [0, room.as_mut_ptr().addr() as u64, room.len() as u64, 0, 0, 0]) };
    &room[..usize::try_from(len).unwrap_or(0)]
}

pub fn now() -> (Date, Time) {
    let mut room = [0; 24];
    let mut numbers = numbers(text(&mut room));
    let mut next = || numbers.next().unwrap_or(0);
    (Date { year: next(), month: next(), day: next() }, Time { hour: next(), minute: next(), second: next() })
}

pub fn seconds_today() -> i32 {
    let (_, Time { hour, minute, second }) = now();
    hour * 3600 + minute * 60 + second
}

impl Date {
    pub fn month_name(self) -> &'static str {
        const NAMES: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        usize::try_from(self.month - 1).ok().and_then(|month| NAMES.get(month)).unwrap_or(&NAMES[0])
    }

    pub fn days_in_month(self) -> i32 {
        let is_leap_year = self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0);
        match self.month {
            4 | 6 | 9 | 11 => 30,
            2 if is_leap_year => 29,
            2 => 28,
            _ => 31,
        }
    }

    /// Zeller's congruence, which counts January and February to the year before. Sunday is 0.
    pub fn weekday(self) -> i32 {
        let Self { year, month, day } =
            if self.month < 3 { Self { year: self.year - 1, month: self.month + 12, ..self } } else { self };
        let (century, year) = (year / 100, year % 100);
        (day + 13 * (month + 1) / 5 + year + year / 4 + century / 4 + 5 * century + 6) % 7
    }
}
