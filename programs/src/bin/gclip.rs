#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;

use draw::Surface;
use programs::faceplate::{DIM, Faceplate, LABEL};
use ulib::keys::ESCAPE;
use ulib::{Canvas, canvas, clipboard, poll_key, sleep_ms};

const SIZE: [i32; 2] = [460, 280];
const SCREEN_Y: i32 = 32;
const COLUMNS: i32 = 54;
const ROWS: i32 = 11;
const TAB: i32 = 4;

fn draw_text(surface: &mut Surface, text: &[u8]) {
    let (mut column, mut row) = (0, 0);
    for &byte in text {
        match byte {
            b'\n' => column = COLUMNS,
            b'\t' => column = (column + TAB) & !(TAB - 1),
            byte => {
                let shown = if matches!(byte, b' '..128) { byte } else { b'.' };
                surface.write([18 + column * 8, SCREEN_Y + 10 + row * 18], [shown], LABEL);
                column += 1;
            }
        }
        if column >= COLUMNS {
            (column, row) = (0, row + 1);
        }
        if row >= ROWS {
            return;
        }
    }
}

fn draw(surface: &mut Surface, text: &[u8]) {
    surface.faceplate(SIZE);
    surface.heading(12, "CLIPBOARD", SIZE[0]);
    let len = format!("{} bytes", text.len());
    surface.write([SIZE[0] - 36 - len.len() as i32 * 8, 10], len, DIM);
    surface.screen([8, SCREEN_Y, SIZE[0] - 16, SIZE[1] - SCREEN_Y - 22]);
    if text.is_empty() {
        surface.write([20, SCREEN_Y + 12], "(empty)", DIM);
    }
    draw_text(surface, text);
    surface.write([12, SIZE[1] - 16], "c clear    q quit", DIM);
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut room = [0; 2047];
    let mut shown_len = None;
    loop {
        let text = clipboard::paste(&mut room);
        if shown_len != Some(text.len()) {
            shown_len = Some(text.len());
            draw(&mut canvas.surface(), text);
            canvas.show();
        }
        match poll_key() {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(b'c' | b'C') => {
                clipboard::copy(b"");
                shown_len = None;
            }
            _ => {}
        }
        sleep_ms(250);
    }
}

ulib::main!(run);
