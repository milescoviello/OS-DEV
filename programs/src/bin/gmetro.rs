#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;

use draw::Surface;
use programs::faceplate::{AMBER, DARK_AMBER, DIM, Faceplate};
use programs::trig::{cosine, sine};
use ulib::keys::{Clicks, DOWN, ESCAPE, UP};
use ulib::sound::beep;
use ulib::{Canvas, canvas, poll_key, sleep_ms, uptime_ms};

const SIZE: [i32; 2] = [280, 240];
const PIVOT: [i32; 2] = [140, 46];
const LENGTH: i32 = 126;
const SWING: i32 = 42;
const FLASH_FRAMES: u32 = 6;
const FIRST_BEAT: u32 = 0xFF_FFC8;
const OTHER_BEAT: u32 = 0xFF_E060;

struct Metronome {
    beats_a_minute: i32,
    beats_a_bar: u64,
    is_running: bool,
    start_ms: u64,
    beat: Option<u64>,
    flash: u32,
}

impl Metronome {
    fn interval_ms(&self) -> u64 {
        60_000 / u64::from(self.beats_a_minute.unsigned_abs())
    }

    fn restart(&mut self, now: u64) {
        self.start_ms = now;
        self.beat = None;
    }

    fn beat_color(&self, beat: u64) -> u32 {
        if beat.is_multiple_of(self.beats_a_bar) { FIRST_BEAT } else { OTHER_BEAT }
    }

    fn tick(&mut self, now: u64) {
        let beat = (now - self.start_ms) / self.interval_ms();
        if self.beat != Some(beat) {
            self.beat = Some(beat);
            self.flash = FLASH_FRAMES;
            let (hertz, ms) = if beat.is_multiple_of(self.beats_a_bar) { (1760, 22) } else { (1047, 14) };
            beep(hertz, ms);
        }
    }

    fn draw_pendulum(&self, surface: &mut Surface, now: u64, flash_color: u32) {
        let around = |length: i32, degrees: i32| {
            [PIVOT[0] + length * sine(degrees) / 1024, PIVOT[1] + length * cosine(degrees) / 1024]
        };
        let both_ways = 2 * self.interval_ms();
        let phase = if self.is_running { (now - self.start_ms) % both_ways * 360 / both_ways } else { 0 };
        for degrees in (-SWING..=SWING).step_by(6) {
            let [x, y] = around(LENGTH + 8, degrees);
            surface.set_pixel(x, y, 0x22_2838);
        }
        let bob = around(LENGTH, SWING * sine(phase as i32) / 1024);
        for x in 0..2 {
            surface.thin_line([PIVOT[0] + x, PIVOT[1]], [bob[0] + x, bob[1]], 0xB0_B8C8);
        }
        surface.disc(bob, 11, if self.flash > 0 { flash_color } else { 0xE0_5858 });
        surface.disc(PIVOT, 4, 0x80_90A8);
    }

    fn draw(&self, surface: &mut Surface, now: u64, flash_color: u32) {
        surface.faceplate(SIZE);
        self.draw_pendulum(surface, now, flash_color);
        let current = self.beat.filter(|_| self.is_running).map(|beat| beat % self.beats_a_bar);
        let first_x = (SIZE[0] - self.beats_a_bar as i32 * 18) / 2 + 5;
        for beat in 0..self.beats_a_bar {
            let (radius, color) = match beat {
                _ if current == Some(beat) => (6, self.beat_color(beat)),
                0 => (4, 0x8A_6A24),
                _ => (4, 0x3A_444E),
            };
            surface.disc([first_x + beat as i32 * 18, 16], radius, color);
        }
        surface.write([12, 12], format!("{}/4", self.beats_a_bar), AMBER);
        let number = format!("{}", self.beats_a_minute);
        let color = if self.is_running { AMBER } else { DARK_AMBER };
        surface.text((SIZE[0] - number.len() as i32 * 24) / 2, SIZE[1] - 56, number.as_bytes(), color, 3);
        surface.write([(SIZE[0] - 24) / 2, SIZE[1] - 60], "BPM", DIM);
        let action = if self.is_running { "stop" } else { "start" };
        surface.write([18, SIZE[1] - 16], format!("space {action}  w/s bpm  2-9 sig  q"), DIM);
    }
}

fn run() -> Result<(), canvas::Error> {
    const STEP: i32 = 5;
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut clicks = Clicks::default();
    let mut metronome = Metronome {
        beats_a_minute: 120,
        beats_a_bar: 4,
        is_running: true,
        start_ms: uptime_ms(),
        beat: None,
        flash: 0,
    };
    let mut flash_color = OTHER_BEAT;
    loop {
        let now = uptime_ms();
        if metronome.is_running {
            metronome.tick(now);
            flash_color = metronome.beat.map_or(flash_color, |beat| metronome.beat_color(beat));
        }
        metronome.draw(&mut canvas.surface(), now, flash_color);
        let is_clicked = clicks.poll().is_some();
        canvas.show();
        metronome.flash = metronome.flash.saturating_sub(1);
        match poll_key() {
            Some(b'q' | ESCAPE) => return Ok(()),
            key if key == Some(b' ') || is_clicked => {
                metronome.is_running = !metronome.is_running;
                metronome.restart(now);
            }
            Some(b'w' | UP) => {
                metronome.beats_a_minute = (metronome.beats_a_minute + STEP).min(240);
                metronome.restart(now);
            }
            Some(b's' | DOWN) => {
                metronome.beats_a_minute = (metronome.beats_a_minute - STEP).max(40);
                metronome.restart(now);
            }
            Some(digit @ b'1'..=b'9') => {
                metronome.beats_a_bar = (digit - b'0').into();
                metronome.restart(now);
            }
            _ => {}
        }
        sleep_ms(if metronome.is_running { 26 } else { 90 });
    }
}

ulib::main!(run);
