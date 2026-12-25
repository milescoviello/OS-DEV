#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;

use draw::Surface;
use programs::faceplate::{AMBER, DARK_AMBER, DIM, Faceplate, LABEL};
use ulib::keys::{BACK, Clicks, DELETE, ESCAPE};
use ulib::{Canvas, canvas, poll_key, sleep_ms};

const SIZE: [i32; 2] = [340, 250];
const MOST_CHARACTERS: usize = 12;
const PLACES: usize = 4;
const ONE: i64 = 10_i64.pow(PLACES as u32);

struct Kind {
    name: &'static str,
    units: &'static [(&'static str, i64)],
}

const TEMPERATURE: usize = 2;
const KINDS: [Kind; 7] = [
    Kind { name: "Length", units: &[("m", 10_000), ("ft", 32_808), ("in", 393_701), ("cm", 1_000_000), ("km", 10)] },
    Kind { name: "Weight", units: &[("kg", 10_000), ("lb", 22_046), ("g", 10_000_000), ("oz", 352_740)] },
    Kind { name: "Temperature", units: &[("C", 0), ("F", 0), ("K", 0)] },
    Kind { name: "Speed", units: &[("m/s", 10_000), ("km/h", 36_000), ("mph", 22_369), ("ft/s", 32_808)] },
    Kind { name: "Area", units: &[("sqm", 10_000), ("sqft", 107_639), ("sqin", 15_500_031), ("sqcm", 100_000_000)] },
    Kind { name: "Volume", units: &[("L", 10_000), ("mL", 10_000_000), ("gal", 2_642), ("cup", 42_268)] },
    Kind { name: "Time", units: &[("day", 10_000), ("hr", 240_000), ("min", 14_400_000), ("sec", 864_000_000)] },
];

fn parse(text: &str) -> i64 {
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let digits = whole.bytes().chain(part.bytes().chain([b'0'; PLACES]).take(PLACES));
    digits.fold(0, |number, digit| number * 10 + i64::from(digit - b'0'))
}

fn to_text(number: i64) -> String {
    let (sign, number) = (if number < 0 { "-" } else { "" }, number.unsigned_abs());
    let one = ONE.unsigned_abs();
    let text = format!("{sign}{}.{:0PLACES$}", number / one, number % one);
    text.trim_end_matches('0').trim_end_matches('.').into()
}

fn convert(kind: usize, from: usize, to: usize, number: i64) -> i64 {
    const FREEZING_F: i64 = 32 * ONE;
    const FREEZING_K: i64 = 2_731_500;
    if kind != TEMPERATURE {
        let units = KINDS[kind].units;
        return number.wrapping_mul(units[to].1) / units[from].1;
    }
    let celsius = match from {
        0 => number,
        1 => (number - FREEZING_F) * 5 / 9,
        _ => number - FREEZING_K,
    };
    match to {
        0 => celsius,
        1 => celsius * 9 / 5 + FREEZING_F,
        _ => celsius + FREEZING_K,
    }
}

fn draw(surface: &mut Surface, kind: usize, from: usize, entry: &str) {
    surface.faceplate(SIZE);
    surface.heading(14, "UNIT CONVERTER", SIZE[0]);
    let Kind { name, units } = &KINDS[kind];
    surface.button([14, 38], name);
    surface.write([210, 42], "INPUT", DIM);
    let shown = if entry.is_empty() { "0" } else { entry };
    surface.text(14, 62, format!("{shown} {}", units[from].0).as_bytes(), LABEL, 2);

    let [x, mut y] = [12, 94];
    surface.screen([x, y, SIZE[0] - 24, SIZE[1] - y - 24]);
    let number = parse(entry);
    for (to, (unit, _)) in units.iter().enumerate().filter(|(to, _)| *to != from) {
        let line = format!("= {} {unit}", to_text(convert(kind, from, to, number)));
        surface.write_glowing([x + 12, y + 14], line, 1, [AMBER, DARK_AMBER]);
        y += 20;
    }
    surface.write([14, SIZE[1] - 15], "c category    u input unit    q quit", DIM);
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut clicks = Clicks::default();
    let mut entry = String::new();
    let (mut kind, mut from) = (0, 0);
    let mut is_changed = true;
    loop {
        let key = poll_key();
        is_changed |= key.is_some();
        match key {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(b'c' | b'C') => (kind, from) = ((kind + 1) % KINDS.len(), 0),
            Some(b'u' | b'U') => from = (from + 1) % KINDS[kind].units.len(),
            Some(digit @ b'0'..=b'9') if entry.len() < MOST_CHARACTERS => entry.push(digit.into()),
            Some(b'.') if entry.len() < MOST_CHARACTERS && !entry.contains('.') => {
                entry.push_str(if entry.is_empty() { "0." } else { "." });
            }
            Some(BACK | DELETE) => _ = entry.pop(),
            _ => {}
        }
        if clicks.poll().is_some() {
            from = (from + 1) % KINDS[kind].units.len();
            is_changed = true;
        }
        if is_changed {
            draw(&mut canvas.surface(), kind, from, &entry);
            canvas.show();
            is_changed = false;
        }
        sleep_ms(50);
    }
}

ulib::main!(run);
