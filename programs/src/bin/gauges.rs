#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;

use draw::{Rect, Surface};
use programs::faceplate::{DARK_AMBER, Faceplate, LABEL};
use programs::load::{self, Memory, Processor};
use programs::trig::{cosine, sine};
use ulib::keys::ESCAPE;
use ulib::{Canvas, canvas, poll_key, sleep_ms};

const SIZE: [i32; 2] = [320, 184];
const RADIUS: i32 = 62;
const WHITE: u32 = 0xFF_FFFF;

fn by_load<T>(percent: i32, [low, middle, high]: [T; 3]) -> T {
    match percent {
        80.. => high,
        50.. => middle,
        _ => low,
    }
}

fn draw_gauge(surface: &mut Surface, [x, y]: [i32; 2], percent: i32, name: &str) {
    let at = |radius: i32, percent: i32| {
        let degrees = 180 - percent * 180 / 100;
        [x + radius * cosine(degrees) / 1024, y - radius * sine(degrees) / 1024]
    };
    for degrees in 0..=180 {
        let color = by_load((180 - degrees) * 100 / 180, [0x40_D060, 0xE8_C040, 0xF0_5050]);
        for radius in RADIUS - 3..=RADIUS {
            let (across, up) = (radius * cosine(degrees) / 1024, radius * sine(degrees) / 1024);
            surface.set_pixel(x + across, y - up, color);
        }
    }
    for quarter in (0..=100).step_by(25) {
        surface.thin_line(at(RADIUS + 1, quarter), at(RADIUS - 7, quarter), 0x80_8890);
    }
    let tip = at(RADIUS - 10, percent);
    for [right, down] in [[0, 0], [1, 0], [0, 1]] {
        surface.thin_line([x + right, y + down], [tip[0] + right, tip[1] + down], WHITE);
    }
    surface.fill(Rect::new(x - 3, y - 3, 7, 7), 0xFF_D040);
    let text = format!("{percent}%");
    let color = by_load(percent, [0x70_E080, 0xF0_D060, 0xF0_7070]);
    surface.write([x - text.len() as i32 * 8 / 2, y - 34], &text, color);
    surface.write([x - name.len() as i32 * 8 / 2, y + 10], name, LABEL);
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut processor = Processor::default();
    loop {
        let used = processor.update(&load::read("/proc/stat"));
        let surface = &mut canvas.surface();
        surface.faceplate(SIZE);
        surface.write([12, 10], "SYSTEM LOAD", LABEL);
        surface.fill(Rect::new(12, 27, 88, 2), DARK_AMBER);
        surface.lamp([SIZE[0] - 24, 11]);
        draw_gauge(surface, [85, 132], used, "CPU");
        draw_gauge(surface, [235, 132], Memory::now().percent, "RAM");
        canvas.show();
        if matches!(poll_key(), Some(b'q' | ESCAPE)) {
            return Ok(());
        }
        sleep_ms(500);
    }
}

ulib::main!(run);
