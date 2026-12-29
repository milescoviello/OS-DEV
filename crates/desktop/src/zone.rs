//! Reads the files of a time zone (RFC 9636).

use crate::system::Date;

const DAY: i64 = 24 * 60 * 60;

fn days_before(year: i64, month: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

pub fn date(seconds: i64) -> Date {
    let (days, rest) = (seconds.div_euclid(DAY), seconds.rem_euclid(DAY));
    let guess = 1970 + days.div_euclid(366);
    let year = (guess..).take_while(|&year| days_before(year, 1) <= days).last().unwrap_or(guess);
    let month = (1..=12).take_while(|&month| days_before(year, month) <= days).last().unwrap_or(1);
    let day = days - days_before(year, month) + 1;
    let [year, month, day, hour, minute, second] =
        [year, month, day, rest / 3600, rest / 60 % 60, rest % 60].map(|part| part as i32);
    Date { year, month, day, hour, minute, second }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    fn header(&mut self) -> Option<[usize; 6]> {
        const RESERVED: usize = 16;
        let start = self.take(4 + RESERVED)?;
        start.starts_with(b"TZif").then_some(())?;
        let mut counts = [0; 6];
        for count in &mut counts {
            *count = u32::from_be_bytes(*self.take(4)?.first_chunk()?) as usize;
        }
        Some(counts)
    }

    fn number(&mut self) -> i64 {
        let is_negative = self.0.first() == Some(&b'-');
        if is_negative || self.0.first() == Some(&b'+') {
            self.0 = &self.0[1..];
        }
        let len = self.0.iter().take_while(|byte| byte.is_ascii_digit()).count().min(6);
        let (digits, rest) = self.0.split_at(len);
        self.0 = rest;
        let number = digits.iter().fold(0, |number, digit| number * 10 + i64::from(digit - b'0'));
        if is_negative { -number } else { number }
    }

    fn follows(&mut self, byte: u8) -> bool {
        let follows = self.0.first() == Some(&byte);
        self.0 = &self.0[usize::from(follows)..];
        follows
    }

    fn time(&mut self) -> i64 {
        let is_negative = self.0.first() == Some(&b'-');
        let hours = self.number().abs();
        let minutes = if self.follows(b':') { self.number() } else { 0 };
        let seconds = if self.follows(b':') { self.number() } else { 0 };
        let time = hours * 3600 + minutes * 60 + seconds;
        if is_negative { -time } else { time }
    }

    fn name(&mut self) -> Option<()> {
        let len = match self.0.first()? {
            b'<' => self.0.iter().position(|&byte| byte == b'>')? + 1,
            _ => self.0.iter().take_while(|byte| byte.is_ascii_alphabetic()).count(),
        };
        (len > 0).then(|| self.0 = &self.0[len..])
    }

    fn change(&mut self, year: i64) -> Option<i64> {
        const USUAL_TIME: i64 = 2 * 3600;
        (self.follows(b',') && self.follows(b'M')).then_some(())?;
        let month = self.number().clamp(1, 12);
        self.follows(b'.').then_some(())?;
        let week = self.number().clamp(1, 5);
        self.follows(b'.').then_some(())?;
        let day = self.number();
        let first = days_before(year, month);
        let next = if month == 12 { days_before(year + 1, 1) } else { days_before(year, month + 1) };
        const THURSDAY: i64 = 4;
        let mut found = first + (day - (first + THURSDAY)).rem_euclid(7) + (week - 1) * 7;
        if found >= next {
            found -= 7;
        }
        let time = if self.follows(b'/') { self.time() } else { USUAL_TIME };
        Some(found * DAY + time)
    }
}

fn offset_by_rule(rule: &[u8], now: i64) -> Option<i64> {
    let mut rule = Reader(rule);
    rule.name()?;
    let usual = -rule.time();
    if rule.name().is_none() {
        return Some(usual);
    }
    let summer = if rule.0.first() == Some(&b',') { usual + 3600 } else { -rule.time() };
    let year = i64::from(date(now + usual).year);
    let (start, end) = (rule.change(year)? - usual, rule.change(year)? - summer);
    let is_summer = if start < end { (start..end).contains(&now) } else { !(end..start).contains(&now) };
    Some(if is_summer { summer } else { usual })
}

pub fn seconds_ahead(file: &[u8], now: i64) -> Option<i64> {
    const OLD_TIME: usize = 4;
    const TIME: usize = 8;
    const KIND: usize = 6;
    let mut file = Reader(file);
    let size = |[marks, universal, leaps, times, kinds, letters]: [usize; 6], time: usize| {
        times * (time + 1) + kinds * KIND + letters + leaps * (time + 4) + marks + universal
    };
    let old = file.header()?;
    file.take(size(old, OLD_TIME))?;
    let counts @ [_, _, _, times, kinds, _] = file.header()?;
    let mut content = Reader(file.take(size(counts, TIME))?);
    let (changes, kinds_after) = (content.take(times * TIME)?, content.take(times)?);
    let kinds = content.take(kinds * KIND)?.as_chunks::<KIND>().0;
    let rule = file.0.strip_prefix(b"\n")?.split(|&byte| byte == b'\n').next()?;
    let passed = changes.as_chunks::<TIME>().0.iter().take_while(|time| i64::from_be_bytes(**time) <= now).count();
    if passed == times && !rule.is_empty() {
        return offset_by_rule(rule, now);
    }
    let kind = passed.checked_sub(1).map_or(0, |last| usize::from(kinds_after[last]));
    let [a, b, c, d, ..] = *kinds.get(kind)?;
    Some(i32::from_be_bytes([a, b, c, d]).into())
}

#[cfg(test)]
mod tests {
    use std::vec::Vec;

    use super::*;

    const NEW_YORK: &[u8] = b"EST5EDT,M3.2.0,M11.1.0";
    const HOUR: i64 = 3600;

    fn shown(seconds: i64) -> [i32; 6] {
        let Date { year, month, day, hour, minute, second } = date(seconds);
        [year, month, day, hour, minute, second]
    }

    #[test]
    fn dates_are_right_over_the_centuries() {
        assert_eq!(shown(0), [1970, 1, 1, 0, 0, 0]);
        assert_eq!(shown(951_782_400), [2000, 2, 29, 0, 0, 0]);
        assert_eq!(shown(1_798_507_102), [2026, 12, 29, 1, 18, 22]);
        assert_eq!(shown(4_107_542_399), [2100, 2, 28, 23, 59, 59]);
        assert_eq!(shown(4_107_542_400), [2100, 3, 1, 0, 0, 0]);
        assert_eq!(shown(-1), [1969, 12, 31, 23, 59, 59]);
    }

    #[test]
    fn a_rule_changes_on_the_right_sundays() {
        let start = 1_772_953_200;
        let end = 1_793_512_800;
        assert_eq!([start, end].map(shown), [[2026, 3, 8, 7, 0, 0], [2026, 11, 1, 6, 0, 0]]);
        for (now, hours) in [(start - 1, -5), (start, -4), (end - 1, -4), (end, -5)] {
            assert_eq!(offset_by_rule(NEW_YORK, now), Some(hours * HOUR), "{now}");
        }
        assert_eq!(offset_by_rule(b"<+0545>-5:45", 0), Some(5 * HOUR + 45 * 60));
        let sydney = b"AEST-10AEDT,M10.1.0,M4.1.0/3";
        assert_eq!(
            [1_768_000_000, 1_783_000_000].map(|now| offset_by_rule(sydney, now)),
            [Some(11 * HOUR), Some(10 * HOUR)]
        );
        assert_eq!(offset_by_rule(b"UTC0", 5), Some(0));
        assert_eq!(offset_by_rule(b"", 5), None);
    }

    #[test]
    fn a_file_says_what_was_before_its_rule() {
        let header = |times: u32, kinds: u32| {
            let counts = [0, 0, 0, times, kinds, 4].map(u32::to_be_bytes);
            [&b"TZif2"[..], &[0; 15], counts.as_flattened()].concat()
        };
        let kind = |offset: i32| [&offset.to_be_bytes()[..], &[0, 0]].concat();
        let file: Vec<u8> = [
            header(0, 1),
            kind(0),
            b"UTC\0".to_vec(),
            header(2, 2),
            [100_i64, 200].map(i64::to_be_bytes).concat(),
            [1, 0].to_vec(),
            kind(60),
            kind(120),
            b"ABC\0".to_vec(),
            b"\nABC-1\n".to_vec(),
        ]
        .concat();
        assert_eq!(
            [50, 100, 199, 200].map(|now| seconds_ahead(&file, now)),
            [Some(60), Some(120), Some(120), Some(HOUR)]
        );
        assert!((0..file.len() - 1).all(|len| seconds_ahead(&file[..len], 150).is_none_or(|found| found == 120)));
    }
}
