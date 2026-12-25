#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;

use draw::{Rect, Surface};
use programs::faceplate::{AMBER, Faceplate};
use programs::trig::{cosine, sine};
use ulib::keys::ESCAPE;
use ulib::time::{Date, Time, now};
use ulib::{Canvas, canvas, poll_key, sleep_ms};

const SIZE: [i32; 2] = [240, 300];
const MIDDLE: i32 = 120;
const RADIUS: i32 = 112;
const WHITE: u32 = 0xFF_FFFF;

const GLYPHS: [[u8; 5]; 12] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
    [0, 2, 0, 2, 0],
    [0, 0, 7, 0, 0],
];

fn glyph(character: u8) -> [u8; 5] {
    GLYPHS[match character {
        b':' => 10,
        b'-' => 11,
        digit => (digit - b'0').into(),
    }]
}

fn write_in_middle(surface: &mut Surface, y: i32, text: &str, scale: i32, color: u32) {
    let advance = 4 * scale;
    let mut left = (SIZE[0] - (text.len() as i32 * advance - scale)) / 2;
    for character in text.bytes() {
        for (row, bits) in (0..).zip(glyph(character)) {
            for column in (0..3).filter(|column| bits >> (2 - column) & 1 != 0) {
                surface.fill(Rect::new(left + column * scale, y + row * scale, scale, scale), color);
            }
        }
        left += advance;
    }
}

fn on_dial(length: i32, degrees: i32) -> [i32; 2] {
    [MIDDLE + length * sine(degrees) / 1024, MIDDLE - length * cosine(degrees) / 1024]
}

fn thick_line(surface: &mut Surface, from: [i32; 2], to: [i32; 2], color: u32) {
    for [x, y] in [[0, 0], [1, 0], [-1, 0], [0, 1], [0, -1]] {
        surface.thin_line([from[0] + x, from[1] + y], [to[0] + x, to[1] + y], color);
    }
}

fn draw_dial(surface: &mut Surface) {
    surface.paint(Rect::new(0, 0, SIZE[0], SIZE[1]), |x, y| {
        let from_middle = (x as i32 - MIDDLE).pow(2) + (y as i32 - MIDDLE).pow(2);
        Some(if from_middle > RADIUS.pow(2) {
            0x1C_2329
        } else if from_middle >= (RADIUS - 3).pow(2) {
            0xE8_E8F0
        } else {
            0x16_1622
        })
    });
    for minute in (0..60).filter(|minute| minute % 5 != 0) {
        surface.thin_line(on_dial(RADIUS - 4, minute * 6), on_dial(RADIUS - 7, minute * 6), 0x55_607A);
    }
    for hour in 0..12 {
        let degrees = hour * 30;
        if hour % 3 == 0 {
            thick_line(surface, on_dial(RADIUS - 4, degrees), on_dial(RADIUS - 17, degrees), WHITE);
        } else {
            surface.thin_line(on_dial(RADIUS - 4, degrees), on_dial(RADIUS - 9, degrees), 0x88_90A0);
        }
    }
}

fn draw(surface: &mut Surface, date: Date, Time { hour, minute, second }: Time) {
    draw_dial(surface);
    let middle = [MIDDLE; 2];
    thick_line(surface, middle, on_dial(RADIUS * 52 / 100, hour % 12 * 30 + minute / 2), WHITE);
    thick_line(surface, middle, on_dial(RADIUS * 76 / 100, minute * 6 + second / 10), 0x6F_B7FF);
    surface.thin_line(middle, on_dial(RADIUS * 88 / 100, second * 6), 0xFF_4444);
    surface.disc(middle, 4, 0xFF_D040);
    surface.raised([0, 0, SIZE[0], SIZE[1]]);
    surface.screen([8, 244, SIZE[0] - 16, 50]);
    write_in_middle(surface, 248, &format!("{hour:02}:{minute:02}:{second:02}"), 4, AMBER);
    let Date { year, month, day } = date;
    write_in_middle(surface, 276, &format!("{year:04}-{month:02}-{day:02}"), 3, 0x90_A8C8);
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut shown = None;
    loop {
        let (date, time) = now();
        let is_new = shown != Some(time.second);
        if is_new {
            shown = Some(time.second);
            draw(&mut canvas.surface(), date, time);
            canvas.show();
        }
        if matches!(poll_key(), Some(b'q' | ESCAPE)) {
            return Ok(());
        }
        sleep_ms(if is_new { 200 } else { 120 });
    }
}

ulib::main!(run);
