use core::sync::atomic::{AtomicU8, AtomicU16, AtomicUsize, Ordering::Relaxed};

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

const CELLS_AT_ONCE: usize = 4;

/// The cursor is atomic because a fault prints without waiting for the console. Every access to the screen's memory
/// takes a microsecond on a real machine, and more in a virtual one, so it is only written, and in large pieces.
struct Screen {
    screen: *mut u64,
    cells: [AtomicU16; CELLS],
    position: AtomicUsize,
    colour: AtomicU8,
}

// SAFETY: `screen` is written in whole pieces, and the rest is atomic.
unsafe impl Sync for Screen {}

static SCREEN: Screen = Screen::new(0xB8000 as *mut u64);

impl Screen {
    const fn new(screen: *mut u64) -> Self {
        Self {
            screen,
            cells: [const { AtomicU16::new(0) }; CELLS],
            position: AtomicUsize::new(0),
            colour: AtomicU8::new(LIGHT_GREY_ON_BLACK),
        }
    }

    fn set(&self, cell: usize, value: u16) {
        self.cells[cell].store(value, Relaxed);
        // SAFETY: `screen` has room for `CELLS` cells, and the array has as many.
        unsafe { self.screen.cast::<u16>().add(cell).write_volatile(value) }
    }

    fn show_all(&self) {
        for (index, cells) in self.cells.as_chunks::<CELLS_AT_ONCE>().0.iter().enumerate() {
            let piece = cells.iter().rev().fold(0, |piece, cell| piece << 16 | u64::from(cell.load(Relaxed)));
            // SAFETY: as in `set`.
            unsafe { self.screen.add(index).write_volatile(piece) };
        }
    }

    fn coloured(&self, byte: u8) -> u16 {
        u16::from_le_bytes([byte, self.colour.load(Relaxed)])
    }

    fn clear(&self) {
        self.cells.iter().for_each(|cell| cell.store(self.coloured(b' '), Relaxed));
        self.show_all();
        self.position.store(0, Relaxed);
    }

    fn scroll(&self) {
        for cell in 0..CELLS {
            let below = self.cells.get(cell + COLUMNS).map_or(self.coloured(b' '), |cell| cell.load(Relaxed));
            self.cells[cell].store(below, Relaxed);
        }
        self.show_all();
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
        let mut shown = [0; CELLS / CELLS_AT_ONCE];
        let screen = Screen::new(shown.as_mut_ptr());
        screen.clear();
        let mut rng = Rng::new(7);
        for round in 0..40 {
            screen.colour.store(rng.byte(), Relaxed);
            for _ in 0..500 {
                screen.put(if rng.below(4) == 0 { rng.pick(b"\n\r\t\x08") } else { rng.byte() });
            }
            let mut fold = Fold::default();
            // SAFETY: the array belongs to this test, and nobody writes to it now.
            let shown = unsafe { screen.screen.cast::<[u16; CELLS]>().read_volatile() };
            shown.into_iter().for_each(|cell| fold.number(cell));
            fold.number(screen.position.load(Relaxed) as i64);
            recording.check_fold(&format!("screen {round}"), &mut fold);
        }
        recording.finish();
    }
}
