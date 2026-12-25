#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;

use draw::Surface;
use programs::faceplate::{AMBER, DARK_AMBER, DIM, Faceplate, GREEN, LABEL};
use ulib::keys::{DOWN, ESCAPE, UP};
use ulib::{Canvas, canvas, clipboard, poll_key, sleep_ms, uptime_ms};

const SIZE: [i32; 2] = [420, 190];
const SCREEN: [i32; 4] = [12, 38, SIZE[0] - 24, 60];
const SHORTEST: usize = 6;
const LONGEST: usize = 32;
const LONGEST_IN_LARGE_TEXT: usize = 24;

const SETS: [(&str, &str); 4] = [
    ("ALL", "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789!@#$%^&*-_=+"),
    ("ALNUM", "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"),
    ("ALPHA", "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"),
    ("DIGITS", "0123456789"),
];

struct Generator(u64);

impl Generator {
    fn from_uptime() -> Self {
        Self(88_172_645_463_325_252 ^ uptime_ms().wrapping_mul(2_654_435_761).wrapping_add(1))
    }

    fn number(&mut self) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33 & 0x7FFF_FFFF) as usize
    }

    fn password(&mut self, len: usize, set: usize) -> String {
        let characters = SETS[set].1.as_bytes();
        (0..len).map(|_| char::from(characters[self.number() % characters.len()])).collect()
    }
}

fn draw(surface: &mut Surface, password: &str, set: &str, is_copied: bool) {
    surface.faceplate(SIZE);
    surface.heading(14, "PASSWORD GENERATOR", SIZE[0]);
    surface.screen(SCREEN);
    let [x, y, width, height] = SCREEN;
    let scale = if password.len() <= LONGEST_IN_LARGE_TEXT { 2 } else { 1 };
    let left = (width - password.len() as i32 * 8 * scale) / 2;
    let at = [x + left.max(8), y + (height - 16 * scale) / 2];
    surface.write_glowing(at, password, scale, [AMBER, DARK_AMBER]);
    let line = y + height + 12;
    surface.write([14, line], format!("LENGTH {}", password.len()), LABEL);
    surface.write([150, line], "MODE", DIM);
    surface.write([190, line], set, GREEN);
    if is_copied {
        surface.write([SIZE[0] - 78, line], "COPIED", GREEN);
    }
    surface.write([14, SIZE[1] - 14], "space new   w/s len   t set   c copy   q quit", DIM);
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut generator = Generator::from_uptime();
    let (mut len, mut set) = (16, 0);
    let mut password = generator.password(len, set);
    let mut is_copied = false;
    let mut is_changed = true;
    loop {
        if is_changed {
            draw(&mut canvas.surface(), &password, SETS[set].0, is_copied);
            canvas.show();
        }
        is_changed = true;
        let key = poll_key();
        match key {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(b' ' | b'r' | b'R') => {}
            Some(b'w' | UP) if len < LONGEST => len += 1,
            Some(b's' | DOWN) if len > SHORTEST => len -= 1,
            Some(b't' | b'T') => set = (set + 1) % SETS.len(),
            Some(b'c' | b'C') => _ = clipboard::copy(password.as_bytes()),
            _ => is_changed = false,
        }
        if is_changed {
            is_copied = matches!(key, Some(b'c' | b'C'));
            if !is_copied {
                password = generator.password(len, set);
            }
        }
        sleep_ms(60);
    }
}

ulib::main!(run);
