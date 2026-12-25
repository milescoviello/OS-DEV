use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use disk::fat::Stamp;
use disk::fat::format::{DoesNotFit, File, volume_with};

/// Howard Hinnant's `civil_from_days`, which begins each year in March.
fn date(days_since_1970: i64) -> [i64; 3] {
    const DAYS_IN_400_YEARS: i64 = 146_097;
    let days = days_since_1970 + 719_468;
    let (era, day) = (days.div_euclid(DAYS_IN_400_YEARS), days.rem_euclid(DAYS_IN_400_YEARS));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (day, month) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    [year + era * 400 + i64::from(month <= 2), month, day]
}

fn stamp() -> Stamp {
    const DAY: i64 = 86_400;
    let given = std::env::var("SOURCE_DATE_EPOCH").ok().and_then(|seconds| seconds.parse().ok());
    let now = || SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as i64);
    let seconds = given.unwrap_or_else(now);
    let [year, month, day] = date(seconds.div_euclid(DAY));
    let second = seconds.rem_euclid(DAY);
    Stamp::new([year, month, day, second / 3600, second / 60 % 60, second % 60].map(|number| number as i32))
}

fn load(path: &String) -> Result<File, String> {
    let content = std::fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    let name = Path::new(path).file_name().unwrap_or_default();
    File::new(name.as_encoded_bytes(), content).ok_or_else(|| format!("{path} does not fit an 8.3 name"))
}

fn write(out: &str, paths: &[String]) -> Result<(), String> {
    let files = paths.iter().map(load).collect::<Result<Vec<_>, _>>()?;
    let image = volume_with(&files, stamp())
        .map_err(|DoesNotFit { index }| format!("out of space writing {}", paths[index]))?;
    std::fs::write(out, image).map_err(|error| format!("{out}: {error}"))?;
    println!("mkfatfs: wrote {out} ({} files)", files.len());
    Ok(())
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let result = match arguments.as_slice() {
        [out, files @ ..] if !files.is_empty() => write(out, files),
        _ => Err("usage: mkfatfs OUTPUT.img FILE...".to_owned()),
    };
    result.map_or_else(
        |error| {
            eprintln!("mkfatfs: {error}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}
