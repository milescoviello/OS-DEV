#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;

use draw::Surface;
use programs::faceplate::{AMBER, DIM, Faceplate};
use ulib::keys::ESCAPE;
use ulib::time::{Time, now};
use ulib::{Canvas, canvas, poll_key, sleep_ms};

const SIZE: [i32; 2] = [248, 212];
const LIT: [u32; 3] = [0x46_E05A, 0x46_C8E0, 0xE8_C040];
const DARK: [u32; 3] = [0x12_3A1C, 0x12_3040, 0x34_2C12];
const NAMES: [&str; 3] = ["Hr", "Min", "Sec"];
const BITS: [i32; 4] = [8, 4, 2, 1];

fn draw(surface: &mut Surface, Time { hour, minute, second }: Time) {
    surface.faceplate(SIZE);
    surface.screen([8, 8, SIZE[0] - 16, 160]);
    for (row, bit) in (0..).zip(BITS) {
        surface.write([16, 44 + row * 32], format!("{bit}"), DIM);
    }
    let mut left = 36;
    for (index, number) in [hour, minute, second].into_iter().enumerate() {
        surface.write([left + 8, 18], NAMES[index], DIM);
        for digit in [number / 10, number % 10] {
            for (row, bit) in (0..).zip(BITS) {
                let color = if digit & bit != 0 { LIT[index] } else { DARK[index] };
                surface.disc([left + 8, 48 + row * 32], 11, color);
            }
            left += 32;
        }
        left += 10;
    }
    surface.screen([8, 176, SIZE[0] - 16, 28]);
    surface.write([(SIZE[0] - 8 * 8) / 2, 182], format!("{hour:02}:{minute:02}:{second:02}"), AMBER);
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut shown = None;
    loop {
        let (_, time) = now();
        if shown != Some(time.second) {
            shown = Some(time.second);
            draw(&mut canvas.surface(), time);
        }
        canvas.show();
        if matches!(poll_key(), Some(b'q' | ESCAPE)) {
            return Ok(());
        }
        sleep_ms(150);
    }
}

ulib::main!(run);
