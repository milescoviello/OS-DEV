#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;

use draw::Surface;
use programs::faceplate::{AMBER, DARK_AMBER, DIM, Faceplate, LABEL};
use ulib::keys::{BACK, DELETE, ESCAPE};
use ulib::{Canvas, canvas, poll_key, sleep_ms};

const SIZE: [i32; 2] = [360, 248];
const MOST_DIGITS: usize = 16;

fn draw(surface: &mut Surface, digits: &str, base: u32) {
    surface.faceplate(SIZE);
    surface.heading(14, "BASE CONVERTER", SIZE[0]);
    let name = match base {
        10 => "DEC INPUT",
        16 => "HEX INPUT",
        _ => "BIN INPUT",
    };
    surface.button([14, 38], name);
    surface.text(14, 60, if digits.is_empty() { "0" } else { digits }.as_bytes(), LABEL, 2);

    let value = u64::from_str_radix(digits, base).unwrap_or(0);
    let [x, mut y] = [12, 88];
    surface.screen([x, y, SIZE[0] - 24, SIZE[1] - y - 22]);
    let character = match u8::try_from(value) {
        Ok(byte @ b' '..=b'~') => format!("'{}'", char::from(byte)),
        _ => String::new(),
    };
    for (name, prefix, text) in [
        ("DEC", "", format!("{value}")),
        ("HEX", "0x", format!("{value:X}")),
        ("OCT", "0o", format!("{value:o}")),
        ("BIN", "0b", format!("{value:b}")),
        ("CHR", "", character),
    ] {
        let line = y + 14;
        surface.write([x + 12, line], name, DARK_AMBER);
        surface.write([x + 60, line], prefix, DARK_AMBER);
        if text.is_empty() {
            surface.write([x + 76, line], "-", DARK_AMBER);
        } else {
            surface.write_glowing([x + 76, line], text, 1, [AMBER, DARK_AMBER]);
        }
        y += 24;
    }
    surface.write([14, SIZE[1] - 16], "type a number    i input base    q quit", DIM);
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut digits = String::new();
    let mut base = 10;
    let mut is_changed = true;
    loop {
        match poll_key() {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(b'i' | b'I') => {
                base = match base {
                    10 => 16,
                    16 => 2,
                    _ => 10,
                };
                digits.clear();
                is_changed = true;
            }
            Some(BACK | DELETE) => is_changed = digits.pop().is_some() || is_changed,
            Some(key) if char::from(key).is_digit(base) && digits.len() < MOST_DIGITS => {
                digits.push(key.into());
                is_changed = true;
            }
            _ => {}
        }
        if is_changed {
            draw(&mut canvas.surface(), &digits, base);
            canvas.show();
            is_changed = false;
        }
        sleep_ms(50);
    }
}

ulib::main!(run);
