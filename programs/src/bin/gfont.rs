#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;

use draw::{Rect, Surface};
use programs::faceplate::{AMBER, DARK_AMBER, DIM, Faceplate, LABEL};
use ulib::keys::{Clicks, DOWN, ESCAPE, LEFT, RIGHT, UP};
use ulib::{Canvas, canvas, poll_key, sleep_ms};

const SIZE: [i32; 2] = [288, 240];
const GRID: [i32; 2] = [22, 26];
const CELL: [i32; 2] = [16, 18];
const ROW: u8 = 16;
const CHARACTERS: u8 = 128;

fn cell(character: u8) -> [i32; 2] {
    [GRID[0] + i32::from(character % ROW) * CELL[0], GRID[1] + i32::from(character / ROW) * CELL[1]]
}

fn character_at([x, y]: [i32; 2]) -> Option<u8> {
    let (column, row) = ((x - GRID[0]) / CELL[0], (y - GRID[1]) / CELL[1]);
    let is_inside = x >= GRID[0] && y >= GRID[1] && column < ROW.into() && row < (CHARACTERS / ROW).into();
    is_inside.then_some(row as u8 * ROW + column as u8)
}

fn draw(surface: &mut Surface, chosen: u8) {
    surface.faceplate(SIZE);
    surface.screen([2, 2, SIZE[0] - 4, 174]);
    for column in 0..ROW {
        surface.write([cell(column)[0] + 4, 10], format!("{column:X}"), DIM);
    }
    for row in 0..CHARACTERS / ROW {
        surface.write([6, cell(row * ROW)[1] + 1], format!("{row:X}"), DIM);
    }
    for character in 0..CHARACTERS {
        let [x, y] = cell(character);
        if character == chosen {
            surface.fill(Rect::new(x, y, CELL[0], CELL[1]), 0x2E_5AA0);
        }
        surface.write([x + 4, y + 1], [character], if character == chosen { 0xFF_FFFF } else { LABEL });
    }
    let bottom = SIZE[1];
    surface.screen([2, bottom - 60, SIZE[0] - 4, 58]);
    surface.write_glowing([18, bottom - 54], [chosen], 3, [AMBER, DARK_AMBER]);
    surface.write([70, bottom - 50], "dec", DIM);
    surface.write([102, bottom - 50], format!("{chosen}"), LABEL);
    surface.write([70, bottom - 28], "hex 0x", DIM);
    surface.write([118, bottom - 28], format!("{chosen:02X}"), LABEL);
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut clicks = Clicks::default();
    let mut chosen = b'A';
    let mut shown = None;
    loop {
        match poll_key() {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(UP | b'w') if chosen >= ROW => chosen -= ROW,
            Some(DOWN | b's') if chosen < CHARACTERS - ROW => chosen += ROW,
            Some(LEFT | b'a') if chosen > 0 => chosen -= 1,
            Some(RIGHT | b'd') if chosen < CHARACTERS - 1 => chosen += 1,
            _ => {}
        }
        chosen = clicks.poll().and_then(character_at).unwrap_or(chosen);
        if shown != Some(chosen) {
            shown = Some(chosen);
            draw(&mut canvas.surface(), chosen);
        }
        canvas.show();
        sleep_ms(60);
    }
}

ulib::main!(run);
