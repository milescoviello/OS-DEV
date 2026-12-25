#![no_std]
#![no_main]

use ulib::keys::ESCAPE;
use ulib::{Canvas, canvas, poll_key, sleep_ms, uptime_ms};

const WIDTH: u16 = 320;
const HEIGHT: u16 = 200;
const FRAME_MS: u32 = 30;
const MS_PER_PHASE: u64 = 16;

fn triangle(v: i32) -> i32 {
    let v = v & 255;
    if v < 128 { v * 2 } else { 511 - v * 2 }
}

fn plasma(x: i32, y: i32, phase: i32) -> u32 {
    let (dx, dy) = (x - i32::from(WIDTH) / 2, y - i32::from(HEIGHT) / 2);
    let across = triangle((x * 2).wrapping_add(phase));
    let down = triangle((y * 2).wrapping_sub(phase));
    let ring = triangle(((dx * dx + dy * dy) >> 7).wrapping_add(phase));
    let [red, green, blue] =
        [triangle(across + ring), triangle(down + ring), triangle((across + down).wrapping_add(phase))];
    u32::from_be_bytes([0, red as u8, green as u8, blue as u8])
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(WIDTH, HEIGHT)?;
    while !matches!(poll_key(), Some(b'q' | ESCAPE)) {
        let phase = (uptime_ms() / MS_PER_PHASE) as i32;
        for (y, row) in (0..).zip(canvas.rows_mut()) {
            for (x, pixel) in (0..).zip(row) {
                *pixel = plasma(x, y, phase);
            }
        }
        canvas.show();
        sleep_ms(FRAME_MS);
    }
    Ok(())
}

ulib::main!(run);
