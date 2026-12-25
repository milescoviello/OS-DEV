#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;

use ulib::Color::*;
use ulib::keys::{DOWN, ESCAPE, LEFT, RIGHT, TAB, UP};
use ulib::sound::beep;
use ulib::{clear, poll_key, print, set_color, sleep_ms, uptime_ms};

const MINUTE_MS: i64 = 60_000;
const LONGEST_MS: i64 = 99 * MINUTE_MS + 59_000;

const DIGITS: [[&str; 5]; 10] = [
    ["###", "# #", "# #", "# #", "###"],
    ["  #", "  #", "  #", "  #", "  #"],
    ["###", "  #", "###", "#  ", "###"],
    ["###", "  #", "###", "  #", "###"],
    ["# #", "# #", "###", "  #", "  #"],
    ["###", "#  ", "###", "  #", "###"],
    ["###", "#  ", "###", "# #", "###"],
    ["###", "  #", "  #", "  #", "  #"],
    ["###", "# #", "###", "# #", "###"],
    ["###", "# #", "###", "  #", "###"],
];
const COLON: [&str; 5] = ["   ", " # ", "   ", " # ", "   "];
const POINT: [&str; 5] = ["   ", "   ", "   ", "   ", " # "];

fn print_large(text: &str) {
    for row in 0..5 {
        print!("  ");
        for character in text.bytes() {
            let glyph = match character {
                b':' => COLON,
                b'.' => POINT,
                digit => DIGITS[usize::from(digit - b'0')],
            };
            print!("{} ", glyph[row]);
        }
        print!("\n");
    }
}

fn to_text(ms: i64) -> String {
    let seconds = ms / 1000;
    format!("{:02}:{:02}", (seconds / 60).min(99), seconds % 60)
}

fn now() -> i64 {
    uptime_ms().cast_signed()
}

#[derive(Default)]
struct Stopwatch {
    before_ms: i64,
    started: Option<i64>,
}

impl Stopwatch {
    fn elapsed(&self) -> i64 {
        self.before_ms + self.started.map_or(0, |start| now() - start)
    }

    fn press(&mut self, key: u8) -> bool {
        match key {
            b' ' => {
                self.before_ms = self.elapsed();
                self.started = if self.started.is_some() { None } else { Some(now()) };
            }
            b'r' if self.started.is_none() => self.before_ms = 0,
            _ => return false,
        }
        true
    }

    fn show(&self) {
        let ms = self.elapsed();
        set_color(if self.started.is_some() { Yellow } else { Green });
        print_large(&format!("{}.{}", to_text(ms), ms / 100 % 10));
        print!(in Green, "\n  Space start/stop    r reset (when stopped)\n");
        print!("  Tab switch mode     q quit\n");
    }
}

struct Countdown {
    set_ms: i64,
    left_ms: i64,
    started: Option<i64>,
    is_ringing: bool,
}

impl Countdown {
    fn left(&self) -> i64 {
        self.started.map_or(self.left_ms, |start| (self.left_ms - (now() - start)).max(0))
    }

    fn press(&mut self, key: u8) -> bool {
        let step = match key {
            b' ' => {
                self.left_ms = self.left();
                self.started = if self.started.is_none() && self.left_ms > 0 { Some(now()) } else { None };
                return true;
            }
            b'r' => {
                self.started = None;
                self.left_ms = self.set_ms;
                return true;
            }
            _ if self.started.is_some() => return false,
            UP => MINUTE_MS,
            DOWN => -MINUTE_MS,
            RIGHT | b'+' => 10_000,
            LEFT | b'-' => -10_000,
            _ => return false,
        };
        self.set_ms = (self.set_ms + step).clamp(0, LONGEST_MS);
        self.left_ms = self.set_ms;
        true
    }

    fn show(&self) {
        if self.is_ringing {
            print_large(&to_text(0));
            print!(in Gold, "\n      *** TIME'S UP! ***\n");
            print!(in Green, "\n  Press any key to dismiss\n");
            return;
        }
        set_color(if self.started.is_some() { Yellow } else { Green });
        print_large(&to_text(self.left()));
        set_color(Green);
        if self.started.is_some() {
            print!("\n  Space pause         r reset\n");
        } else {
            print!("\n  Up/Dn +/- 1 min   Lt/Rt +/- 10 sec\n  Space start         r reset\n");
        }
        print!("  Tab switch mode     q quit\n");
    }
}

fn show(is_countdown: bool, stopwatch: &Stopwatch, countdown: &Countdown) {
    clear();
    print!(in Cyan, "  == Timer ==   ");
    print!("{}\n\n", if is_countdown { "Stopwatch   [ TIMER ]" } else { "[ STOPWATCH ]   Timer" });
    set_color(Green);
    if is_countdown {
        countdown.show();
    } else {
        stopwatch.show();
    }
}

fn run() {
    const LOOK_AGAIN_MS: u32 = 70;
    let mut stopwatch = Stopwatch::default();
    let mut countdown = Countdown { set_ms: MINUTE_MS, left_ms: MINUTE_MS, started: None, is_ringing: false };
    let mut is_countdown = false;
    show(is_countdown, &stopwatch, &countdown);
    loop {
        let key = poll_key();
        if is_countdown && countdown.started.is_some() && countdown.left() == 0 {
            countdown = Countdown { left_ms: 0, started: None, is_ringing: true, ..countdown };
            show(is_countdown, &stopwatch, &countdown);
            for _ in 0..4 {
                beep(880, 150);
                sleep_ms(80);
            }
        }
        let is_changed = match key {
            Some(b'q' | ESCAPE) => return,
            Some(_) if is_countdown && countdown.is_ringing => {
                countdown.is_ringing = false;
                countdown.left_ms = countdown.set_ms;
                true
            }
            Some(TAB) => {
                is_countdown = !is_countdown;
                true
            }
            Some(key) if is_countdown => countdown.press(key),
            Some(key) => stopwatch.press(key),
            None => {
                if if is_countdown { countdown.started.is_some() } else { stopwatch.started.is_some() } {
                    show(is_countdown, &stopwatch, &countdown);
                }
                false
            }
        };
        if is_changed {
            show(is_countdown, &stopwatch, &countdown);
        } else {
            sleep_ms(LOOK_AGAIN_MS);
        }
    }
}

ulib::main!(run);
