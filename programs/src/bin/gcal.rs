#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;

use draw::{Rect, Surface};
use programs::faceplate::Faceplate;
use ulib::keys::{ESCAPE, LEFT, RIGHT};
use ulib::time::{Date, now};
use ulib::{Canvas, canvas, poll_key, sleep_ms};

const SIZE: [i32; 2] = [240, 250];
const LEFT_EDGE: i32 = 8;
const NAMES_Y: i32 = 36;
const CELL: [i32; 2] = [32, 26];
const NAMES: [&str; 7] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];

fn is_weekend(column: i32) -> bool {
    column == 0 || column == 6
}

fn draw(surface: &mut Surface, today: Date, months_away: i32) {
    let months = today.year * 12 + today.month - 1 + months_away;
    let month = Date { year: months.div_euclid(12), month: months.rem_euclid(12) + 1, day: 1 };
    surface.fill(Rect::EVERYTHING, 0x10_121A);
    let title = format!("{} {:04}", month.month_name(), month.year);
    surface.write([(SIZE[0] - title.len() as i32 * 8) / 2, 8], &title, 0x8F_D0FF);
    surface.fill(Rect::new(LEFT_EDGE, 28, SIZE[0] - 16, 1), 0x2A_2E3A);
    for (column, name) in (0..).zip(NAMES) {
        let color = if is_weekend(column) { 0xD0_8080 } else { 0x90_A0C0 };
        surface.write([LEFT_EDGE + column * CELL[0] + (CELL[0] - 16) / 2, NAMES_Y], name, color);
    }
    let first = month.weekday();
    for day in 1..=month.days_in_month() {
        let (column, row) = ((first + day - 1) % 7, (first + day - 1) / 7);
        let (x, y) = (LEFT_EDGE + column * CELL[0], NAMES_Y + 22 + row * CELL[1]);
        let is_today = Date { day, ..month } == today;
        if is_today {
            surface.fill(Rect::new(x + 1, y - 3, CELL[0] - 2, 22), 0x2C_5AA0);
        }
        let color = match column {
            _ if is_today => 0xFF_FFFF,
            0 | 6 => 0xC0_9090,
            _ => 0xD0_D0D8,
        };
        let text = format!("{day}");
        surface.write([x + (CELL[0] - text.len() as i32 * 8) / 2, y], &text, color);
    }
    let help = if months_away == 0 { "p/n month  q quit" } else { "p/n month  t today  q quit" };
    surface.write([8, SIZE[1] - 18], help, 0x6A_7A88);
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut months_away = 0;
    let mut shown = None;
    loop {
        let (today, _) = now();
        if shown != Some((today.day, months_away)) {
            shown = Some((today.day, months_away));
            draw(&mut canvas.surface(), today, months_away);
        }
        canvas.show();
        match poll_key() {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(LEFT | b'p' | b'P') => months_away -= 1,
            Some(RIGHT | b'n' | b'N') => months_away += 1,
            Some(b't' | b'T' | b'.') => months_away = 0,
            _ => {}
        }
        sleep_ms(120);
    }
}

ulib::main!(run);
