use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub fn push_number(out: &mut Vec<u8>, value: i64) {
    out.extend_from_slice(format!("{value}").as_bytes());
}

pub fn mode(mode: u32) -> String {
    let kind = match mode & 0xF000 {
        0x4000 => 'd',
        0xA000 => 'l',
        _ => '-',
    };
    let rights = "rwxrwxrwx".chars().zip(0..).map(|(right, bit)| if mode & 0o400 >> bit != 0 { right } else { '-' });
    core::iter::once(kind).chain(rights).collect()
}

pub fn short_size(bytes: u64) -> String {
    const STEP: u64 = 1024;
    if bytes < STEP {
        return format!("{bytes}");
    }
    let mut unit = STEP;
    let mut names = ['K', 'M', 'G', 'T', 'P'].into_iter();
    let mut name = names.next();
    while bytes / unit >= STEP
        && let Some(next) = names.next()
    {
        (unit, name) = (unit * STEP, Some(next));
    }
    let (whole, name) = (bytes / unit, name.unwrap_or(' '));
    if whole < 10 { format!("{whole}.{}{name}", bytes % unit * 10 / unit) } else { format!("{whole}{name}") }
}

/// Howard Hinnant's `civil_from_days`, which begins each year in March.
fn date(days_since_1970: i64) -> (i64, i64, i64) {
    let days = days_since_1970 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

pub fn time(seconds_since_1970: u64) -> String {
    const DAY: u64 = 86_400;
    let (year, month, day) = date((seconds_since_1970 / DAY) as i64);
    let minutes = seconds_since_1970 % DAY / 60;
    format!("{:04}-{month:02}-{day:02} {:02}:{:02}", year % 10_000, minutes / 60, minutes % 60)
}
