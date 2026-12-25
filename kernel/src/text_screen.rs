use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering::Relaxed};

use crate::port::Port;

#[derive(Clone, Copy)]
pub enum Colour {
    Black = 0,
    LightGrey = 7,
    LightCyan = 11,
}

const COLUMNS: usize = 80;
const ROWS: usize = 25;
const CELLS: usize = COLUMNS * ROWS;
const TAB: usize = 4;
const LIGHT_GREY_ON_BLACK: u8 = 0x07;
const CURSOR_HIGH: u8 = 14;
const CURSOR_LOW: u8 = 15;

// SAFETY: only this module uses the text screen's controller.
const CONTROLLER_INDEX: Port<u8> = unsafe { Port::new(0x3D4) };
// SAFETY: as above.
const CONTROLLER_DATA: Port<u8> = unsafe { Port::new(0x3D5) };

/// The cursor is atomic because a fault prints without waiting for the console.
struct Screen {
    cells: *mut u16,
    position: AtomicUsize,
    colour: AtomicU8,
}

// SAFETY: `cells` is written one cell at a time, and the rest is atomic.
unsafe impl Sync for Screen {}

static SCREEN: Screen = Screen::new(0xB8000 as *mut u16);

impl Screen {
    const fn new(cells: *mut u16) -> Self {
        Self { cells, position: AtomicUsize::new(0), colour: AtomicU8::new(LIGHT_GREY_ON_BLACK) }
    }

    fn set(&self, cell: usize, value: u16) {
        assert!(cell < CELLS);
        // SAFETY: `cells` points to `CELLS` cells.
        unsafe { self.cells.add(cell).write_volatile(value) }
    }

    fn get(&self, cell: usize) -> u16 {
        assert!(cell < CELLS);
        // SAFETY: as in `set`.
        unsafe { self.cells.add(cell).read_volatile() }
    }

    fn coloured(&self, byte: u8) -> u16 {
        u16::from_le_bytes([byte, self.colour.load(Relaxed)])
    }

    fn clear(&self) {
        (0..CELLS).for_each(|cell| self.set(cell, self.coloured(b' ')));
        self.position.store(0, Relaxed);
    }

    fn scroll(&self) {
        (COLUMNS..CELLS).for_each(|cell| self.set(cell - COLUMNS, self.get(cell)));
        (CELLS - COLUMNS..CELLS).for_each(|cell| self.set(cell, self.coloured(b' ')));
    }

    fn put(&self, byte: u8) {
        let position = self.position.load(Relaxed);
        let column = position % COLUMNS;
        let row_start = position - column;
        let next = match byte {
            b'\n' => row_start + COLUMNS,
            b'\r' => row_start,
            b'\t' => row_start + (column + TAB) / TAB * TAB,
            0x08 => {
                let cell = row_start + column.saturating_sub(1);
                self.set(cell, self.coloured(b' '));
                cell
            }
            _ => {
                self.set(position, self.coloured(byte));
                position + 1
            }
        };
        if next >= CELLS {
            self.scroll();
        }
        self.position.store(if next >= CELLS { CELLS - COLUMNS } else { next }, Relaxed);
    }
}

fn show_cursor() {
    let [low, high] = (SCREEN.position.load(Relaxed) as u16).to_le_bytes();
    CONTROLLER_INDEX.write(CURSOR_LOW);
    CONTROLLER_DATA.write(low);
    CONTROLLER_INDEX.write(CURSOR_HIGH);
    CONTROLLER_DATA.write(high);
}

pub fn start() {
    SCREEN.clear();
    show_cursor();
}

pub fn put(byte: u8) {
    SCREEN.put(byte);
    show_cursor();
}

pub fn set_colour(foreground: Colour, background: Colour) {
    SCREEN.colour.store((background as u8) << 4 | foreground as u8, Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

    #[test]
    fn the_screen_shows_what_the_c_driver_showed() {
        let mut recording = Recording::open("text_screen");
        let mut cells = [0; CELLS];
        let screen = Screen::new(cells.as_mut_ptr());
        screen.clear();
        let mut rng = Rng::new(7);
        for round in 0..40 {
            screen.colour.store(rng.byte(), Relaxed);
            for _ in 0..500 {
                screen.put(if rng.below(4) == 0 { rng.pick(b"\n\r\t\x08") } else { rng.byte() });
            }
            let mut fold = Fold::default();
            (0..CELLS).for_each(|cell| fold.number(screen.get(cell)));
            fold.number(screen.position.load(Relaxed) as i64);
            recording.check_fold(&format!("screen {round}"), &mut fold);
        }
        recording.finish();
    }
}
