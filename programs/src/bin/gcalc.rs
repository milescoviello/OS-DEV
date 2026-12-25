#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;

use draw::{Rect, Surface};
use programs::faceplate::{AMBER, DARK_AMBER, DIM, Faceplate, LABEL};
use programs::fixed_point::{ONE, parse, to_text};
use ulib::keys::{BACK, Clicks, DELETE, ENTER, ESCAPE};
use ulib::{Canvas, canvas, clipboard, poll_key, sleep_ms};

const SIZE: [i32; 2] = [232, 340];
const FIRST_KEY: [i32; 2] = [8, 70];
const KEY_SIZE: [i32; 2] = [52, 44];
const KEY_STEP: [i32; 2] = [56, 48];
const KEYS: [&[u8]; 5] = [b"789/", b"456*", b"123-", b"0.=+", &[b'C', BACK, b'%']];
const MOST_CHARACTERS: usize = 12;
const SHOWN_CHARACTERS: usize = 9;

fn keys() -> impl Iterator<Item = (u8, [i32; 2])> {
    (0..).zip(KEYS).flat_map(|(row, keys)| {
        (0..)
            .zip(keys)
            .map(move |(column, &key)| (key, [FIRST_KEY[0] + column * KEY_STEP[0], FIRST_KEY[1] + row * KEY_STEP[1]]))
    })
}

#[derive(Default)]
struct Calculator {
    register: i64,
    pending: Option<u8>,
    entry: String,
    last_key: Option<u8>,
}

impl Calculator {
    fn value(&self) -> i64 {
        if self.entry.is_empty() { self.register } else { parse(&self.entry) }
    }

    fn finish(&mut self, value: i64) {
        *self = Self { register: value, last_key: self.last_key, ..Self::default() };
    }

    fn result(&self) -> i64 {
        let (a, b) = (self.register, self.value());
        match self.pending {
            Some(b'+') => a.wrapping_add(b),
            Some(b'-') => a.wrapping_sub(b),
            Some(b'*') => a.wrapping_mul(b) / ONE,
            Some(b'/') if b != 0 => a.wrapping_mul(ONE).wrapping_div(b),
            Some(b'/') => 0,
            _ => b,
        }
    }

    fn change_sign(&mut self) {
        if self.entry.is_empty() {
            self.register = self.register.wrapping_neg();
        } else if self.entry.starts_with('-') {
            self.entry.remove(0);
        } else {
            self.entry.insert(0, '-');
        }
    }

    fn shown(&self) -> String {
        if self.entry.is_empty() { to_text(self.register) } else { self.entry.clone() }
    }

    fn press(&mut self, key: u8) -> bool {
        const LARGEST_FOR_ROOT: i64 = 900_000_000_000_000;
        let has_room = self.entry.len() < MOST_CHARACTERS;
        let key = match key {
            b'x' | b'X' => b'*',
            ENTER | b'\r' => b'=',
            DELETE => BACK,
            b'c' | b'C' => b'C',
            key => key.to_ascii_lowercase(),
        };
        match key {
            b'0'..=b'9' if has_room => self.entry.push(key.into()),
            b'.' if has_room && !self.entry.contains('.') => {
                self.entry.push_str(if self.entry.is_empty() { "0." } else { "." });
            }
            b'0'..=b'9' | b'.' => {}
            b'+' | b'-' | b'*' | b'/' => {
                self.finish(self.result());
                self.pending = Some(key);
            }
            b'=' => self.finish(self.result()),
            b'%' => self.finish(self.value() / 100),
            b's' => {
                let value = self.value();
                let is_in_range = (1..=LARGEST_FOR_ROOT).contains(&value);
                self.finish(if is_in_range { (value * ONE).isqrt() } else { value });
            }
            b'i' => {
                let value = self.value();
                self.finish(if value == 0 { 0 } else { ONE * ONE / value });
            }
            b'n' => self.change_sign(),
            b'C' => self.finish(0),
            b'y' => _ = clipboard::copy(self.shown().as_bytes()),
            BACK => _ = self.entry.pop(),
            _ => return false,
        }
        self.last_key = Some(key);
        true
    }

    fn draw(&self, surface: &mut Surface) {
        surface.faceplate(SIZE);
        surface.screen([8, 8, SIZE[0] - 16, 52]);
        if let Some(operator) = self.pending {
            surface.write([14, 14], [operator], DARK_AMBER);
        }
        let shown = self.shown();
        let shown = &shown[shown.len().saturating_sub(SHOWN_CHARACTERS)..];
        let left = (SIZE[0] - 12 - shown.len() as i32 * 24).max(12);
        surface.write_glowing([left, 24], shown, 3, [AMBER, DARK_AMBER]);
        for (key, [x, y]) in keys() {
            let (face, color) = match key {
                _ if self.last_key == Some(key) => (0x2A_6E50, 0xEF_FFF4),
                b'/' | b'*' | b'-' | b'+' | b'=' | b'%' => (0x3A_2E1A, AMBER),
                b'C' | BACK => (0x3A_2226, 0xF0_A6A6),
                _ => (0x2C_383E, LABEL),
            };
            surface.fill(Rect::new(x, y, KEY_SIZE[0], KEY_SIZE[1]), face);
            surface.raised([x, y, KEY_SIZE[0], KEY_SIZE[1]]);
            let name = if key == BACK { b'<' } else { key };
            surface.text(x + (KEY_SIZE[0] - 16) / 2, y + (KEY_SIZE[1] - 16) / 2, &[name], color, 2);
        }
        surface.write([8, SIZE[1] - 16], "s:sqrt i:1/x n:+/- y:copy", DIM);
    }
}

fn key_at([x, y]: [i32; 2]) -> Option<u8> {
    let is_at =
        |[left, top]: [i32; 2]| (left..left + KEY_SIZE[0]).contains(&x) && (top..top + KEY_SIZE[1]).contains(&y);
    keys().find(|&(_, at)| is_at(at)).map(|(key, _)| key)
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut clicks = Clicks::default();
    let mut calculator = Calculator::default();
    let mut is_changed = true;
    loop {
        match poll_key() {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(key) => is_changed |= calculator.press(key),
            None => {}
        }
        if let Some(key) = clicks.poll().and_then(key_at) {
            is_changed |= calculator.press(key);
        }
        if is_changed {
            calculator.draw(&mut canvas.surface());
            canvas.show();
            is_changed = false;
        }
        sleep_ms(40);
    }
}

ulib::main!(run);
