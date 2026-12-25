#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;

use draw::{Rect, Surface};
use programs::faceplate::{DIM, Faceplate};
use programs::trig::{cosine, sine};
use ulib::keys::{BACK, Clicks, DOWN, ESCAPE, UP};
use ulib::sound::beep;
use ulib::{Canvas, canvas, poll_key, sleep_ms, uptime_ms};

const SIZE: [i32; 2] = [240, 212];
const DIAL: [i32; 2] = [SIZE[0] / 2, 140];
const RADIUS: i32 = 44;
const MINUTE_MS: u64 = 60_000;
const MOST_MINUTES: u64 = 99;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Stopped,
    Running { end_ms: u64 },
    Done,
}

struct Timer {
    minutes: u64,
    left_ms: u64,
    state: State,
}

impl Timer {
    fn set(&mut self, minutes: u64) {
        self.minutes = minutes.clamp(1, MOST_MINUTES);
        self.left_ms = self.minutes * MINUTE_MS;
        self.state = State::Stopped;
    }

    fn start_or_pause(&mut self, now: u64) {
        match self.state {
            State::Running { end_ms } => {
                self.left_ms = end_ms.saturating_sub(now);
                self.state = State::Stopped;
            }
            _ if self.left_ms > 0 => self.state = State::Running { end_ms: now + self.left_ms },
            _ => {}
        }
    }

    fn left(&self, now: u64) -> u64 {
        if let State::Running { end_ms } = self.state { end_ms.saturating_sub(now) } else { self.left_ms }
    }

    fn draw(&self, surface: &mut Surface, now: u64) {
        let is_paused = self.left_ms > 0 && self.left_ms < self.minutes * MINUTE_MS;
        let (color, help) = match self.state {
            State::Done => (0xF0_5858, "DONE!    r reset  q quit"),
            State::Running { .. } => (0x5C_E05C, "RUNNING  space pause  r reset"),
            State::Stopped if is_paused => (0xE8_C040, "PAUSED   space resume  r reset"),
            State::Stopped => (0x50_C8E0, "type min  w/s +-  space go"),
        };
        let left = self.left(now);
        let seconds = left.div_ceil(1000);
        surface.faceplate(SIZE);
        surface.screen([8, 12, SIZE[0] - 16, 56]);
        let text = format!("{:02}:{:02}", seconds / 60 % 100, seconds % 60);
        surface.write_glowing([(SIZE[0] - 5 * 24) / 2, 16], text, 3, [color, color >> 1 & 0x7F_7F7F]);
        let around = |degrees| [DIAL[0] + RADIUS * sine(degrees) / 1024, DIAL[1] - RADIUS * cosine(degrees) / 1024];
        for degrees in (0..360).step_by(4) {
            let [x, y] = around(degrees);
            surface.set_pixel(x, y, 0x33_414A);
        }
        for degrees in (0..(left * 360 / (self.minutes * MINUTE_MS)) as i32).step_by(4) {
            let [x, y] = around(degrees);
            surface.fill(Rect::new(x - 2, y - 2, 4, 4), color);
        }
        surface.write([8, SIZE[1] - 16], help, DIM);
    }
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut clicks = Clicks::default();
    let mut timer = Timer { minutes: 5, left_ms: 5 * MINUTE_MS, state: State::Stopped };
    let mut typed: Option<u64> = None;
    let mut shown_seconds = None;
    loop {
        let now = uptime_ms();
        let key = poll_key();
        let is_clicked = clicks.poll().is_some();
        let is_running = matches!(timer.state, State::Running { .. });
        let mut is_changed = true;
        match key {
            Some(b'q' | ESCAPE) => return Ok(()),
            key if key == Some(b' ') || is_clicked => {
                timer.start_or_pause(now);
                typed = None;
            }
            Some(b'w' | UP) if !is_running => timer.set(timer.minutes + 1),
            Some(b's' | DOWN) if !is_running => timer.set(timer.minutes - 1),
            Some(b'r' | b'R') => timer.set(timer.minutes),
            Some(digit @ b'0'..=b'9') if !is_running => {
                let minutes = (typed.unwrap_or(0) * 10 + u64::from(digit - b'0')).min(MOST_MINUTES);
                typed = Some(minutes);
                timer.set(minutes);
            }
            Some(BACK) if !is_running && let Some(minutes) = &mut typed => {
                *minutes /= 10;
                timer.set(*minutes);
            }
            _ => is_changed = false,
        }
        if key.is_some_and(|key| key != BACK && !key.is_ascii_digit()) {
            typed = None;
        }
        if is_running && timer.left(now) == 0 && matches!(timer.state, State::Running { .. }) {
            timer.left_ms = 0;
            timer.state = State::Done;
            is_changed = true;
            for _ in 0..3 {
                beep(1000, 140);
                sleep_ms(70);
            }
        }
        let seconds = timer.left(now).div_ceil(1000);
        if is_changed || shown_seconds != Some(seconds) {
            shown_seconds = Some(seconds);
            timer.draw(&mut canvas.surface(), now);
            canvas.show();
        }
        sleep_ms(if matches!(timer.state, State::Running { .. }) { 150 } else { 120 });
    }
}

ulib::main!(run);
