#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use draw::{Rect, Surface};
use programs::faceplate::{AMBER, DARK_AMBER, DIM, Faceplate, GREEN};
use programs::trig::{cosine, sine};
use ulib::keys::{Clicks, ESCAPE};
use ulib::{Canvas, canvas, poll_key, sleep_ms, uptime_ms};

const SIZE: [i32; 2] = [224, 300];
const DIAL: [i32; 2] = [SIZE[0] / 2, 124];
const RADIUS: i32 = 34;
const LAPS_Y: i32 = 170;
const MOST_LAPS: usize = 40;
const SHOWN_LAPS: usize = 6;

fn to_text(ms: u64) -> String {
    format!("{:02}:{:02}.{}", ms / 60_000 % 100, ms / 1000 % 60, ms / 100 % 10)
}

fn on_dial(length: i32, degrees: i32) -> [i32; 2] {
    [DIAL[0] + length * sine(degrees) / 1024, DIAL[1] - length * cosine(degrees) / 1024]
}

#[derive(Default)]
struct Stopwatch {
    before_ms: u64,
    started: Option<u64>,
    laps: Vec<u64>,
}

impl Stopwatch {
    fn elapsed(&self, now: u64) -> u64 {
        self.before_ms + self.started.map_or(0, |start| now - start)
    }

    fn draw(&self, surface: &mut Surface, now: u64) {
        let is_running = self.started.is_some();
        let ms = self.elapsed(now);
        surface.faceplate(SIZE);
        surface.screen([8, 12, SIZE[0] - 16, 56]);
        let color = if is_running { AMBER } else { DARK_AMBER };
        surface.write_glowing([(SIZE[0] - 7 * 24) / 2, 16], to_text(ms), 3, [color, DARK_AMBER]);
        for degrees in (0..360).step_by(3) {
            let [x, y] = on_dial(RADIUS, degrees);
            surface.set_pixel(x, y, 0x33_414A);
        }
        let hand = on_dial(RADIUS - 4, (ms % 1000 * 360 / 1000) as i32);
        surface.thin_line(DIAL, hand, if is_running { GREEN } else { DIM });
        surface.fill(Rect::new(DIAL[0] - 2, DIAL[1] - 2, 5, 5), AMBER);
        self.draw_laps(surface);
        let help = if is_running { "space stop  l lap  r reset" } else { "space start  r reset" };
        surface.write([8, SIZE[1] - 16], help, DIM);
    }

    fn draw_laps(&self, surface: &mut Surface) {
        surface.screen([8, LAPS_Y, SIZE[0] - 16, SIZE[1] - LAPS_Y - 24]);
        if self.laps.is_empty() {
            surface.write([18, LAPS_Y + 8], "- press l for a lap -", DIM);
        }
        let first = self.laps.len().saturating_sub(SHOWN_LAPS);
        for (y, lap) in (LAPS_Y + 8..).step_by(16).zip(first..self.laps.len()) {
            let before = if lap > 0 { self.laps[lap - 1] } else { 0 };
            let text = format!("L{:02}  {}", lap + 1, to_text(self.laps[lap] - before));
            surface.write([18, y], text, if lap + 1 == self.laps.len() { AMBER } else { GREEN });
        }
    }
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut clicks = Clicks::default();
    let mut watch = Stopwatch::default();
    let mut is_changed = true;
    loop {
        let now = uptime_ms();
        let key = poll_key();
        let is_clicked = clicks.poll().is_some();
        is_changed |= key.is_some() || is_clicked;
        match key {
            Some(b'q' | ESCAPE) => return Ok(()),
            key if key == Some(b' ') || is_clicked => {
                watch.before_ms = watch.elapsed(now);
                watch.started = if watch.started.is_some() { None } else { Some(now) };
            }
            Some(b'r' | b'R') => watch = Stopwatch::default(),
            Some(b'l' | b'L') if watch.started.is_some() && watch.laps.len() < MOST_LAPS => {
                watch.laps.push(watch.elapsed(now));
            }
            _ => {}
        }
        if watch.started.is_some() || is_changed {
            watch.draw(&mut canvas.surface(), uptime_ms());
            canvas.show();
            is_changed = false;
        }
        sleep_ms(if watch.started.is_some() { 40 } else { 110 });
    }
}

ulib::main!(run);
