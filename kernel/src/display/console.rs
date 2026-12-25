use core::arch::x86_64::_rdtsc;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use draw::Rect;
use font::{HEIGHT, WIDTH};

use super::{bochs, display, fill, glyph, size};
use crate::lock::Lock;
use crate::{console, log};

const COLOR: u32 = 0xD0D0D0;
const BACKGROUND: u32 = 0x0A0A18;
const TAB: usize = 4;

/// Moving the whole picture takes about 3.5 million cycles, 98 % of what the console costs, so it moves by several
/// lines at once.
const LINES_PER_SCROLL: usize = 8;

/// The largest first. A display with less memory refuses it.
const MODES: [[u16; 2]; 3] = [[2560, 1440], [1920, 1200], [1280, 960]];

#[derive(Clone, Copy)]
struct Cursor {
    column: usize,
    line: usize,
}

static CURSOR: Lock<Cursor> = Lock::new(Cursor { column: 0, line: 0 });

static CHARACTERS: AtomicU64 = AtomicU64::new(0);
static LINES: AtomicU64 = AtomicU64::new(0);
static SCROLLS: AtomicU64 = AtomicU64::new(0);
static GLYPH_CYCLES: AtomicU64 = AtomicU64::new(0);
static SCROLL_CYCLES: AtomicU64 = AtomicU64::new(0);

fn grid() -> [usize; 2] {
    let [width, height] = size();
    [width / WIDTH, height / HEIGHT]
}

fn measured(cycles: &AtomicU64, run: impl FnOnce()) {
    // SAFETY: reads a counter.
    let start = unsafe { _rdtsc() };
    run();
    // SAFETY: as above.
    cycles.fetch_add(unsafe { _rdtsc() } - start, Relaxed);
}

/// A panic does not scroll: its first lines are the important ones, and the serial port gets all of them.
fn next_line(cursor: Cursor) -> Cursor {
    let [_, lines] = grid();
    let line = cursor.line + 1;
    if line < lines {
        LINES.fetch_add(1, Relaxed);
        return Cursor { column: 0, line };
    }
    if console::is_panicking() {
        return Cursor { column: 0, line: lines.saturating_sub(1) };
    }
    let count = LINES_PER_SCROLL.min(lines);
    measured(&SCROLL_CYCLES, || {
        if let Some(mut display) = display() {
            display.scroll_up(count * HEIGHT, BACKGROUND);
        }
    });
    SCROLLS.fetch_add(1, Relaxed);
    LINES.fetch_add(1, Relaxed);
    Cursor { column: 0, line: lines - count }
}

fn draw(cursor: Cursor, character: u8) {
    let [x, y] = [cursor.column * WIDTH, cursor.line * HEIGHT].map(|place| place as i32);
    glyph(x, y, character, COLOR, BACKGROUND);
}

fn moved_to(cursor: Cursor, column: usize) -> Cursor {
    if column < grid()[0] { Cursor { column, ..cursor } } else { next_line(cursor) }
}

pub fn put(byte: u8) {
    let cursor = *CURSOR.lock();
    let next = match byte {
        b'\n' => next_line(cursor),
        b'\r' => Cursor { column: 0, ..cursor },
        8 => {
            let before = Cursor { column: cursor.column.saturating_sub(1), ..cursor };
            if cursor.column > 0 {
                draw(before, b' ');
            }
            before
        }
        b'\t' => moved_to(cursor, (cursor.column + TAB) & !(TAB - 1)),
        _ => {
            measured(&GLYPH_CYCLES, || draw(cursor, byte));
            CHARACTERS.fetch_add(1, Relaxed);
            moved_to(cursor, cursor.column + 1)
        }
    };
    *CURSOR.lock() = next;
}

fn choose_mode(wanted: [u16; 2]) -> Option<()> {
    if wanted[0] != 0 && wanted[1] != 0 && bochs::set_mode(wanted).is_some() {
        log!("[fb] {}x{} 32-bpp via Bochs DISPI (requested by fbres=)", wanted[0], wanted[1]);
        return Some(());
    }
    let index = MODES.iter().position(|&mode| bochs::set_mode(mode).is_some())?;
    let refused = if index > 0 { " (a larger mode was refused: not enough video memory)" } else { "" };
    log!("[fb] {}x{} 32-bpp via Bochs DISPI{refused}", MODES[index][0], MODES[index][1]);
    Some(())
}

/// A display that the boot loader set up is used as it is.
pub fn start(wanted: [u16; 2]) -> Option<()> {
    if size()[0] == 0 {
        choose_mode(wanted)?;
    }
    fill(Rect::EVERYTHING, BACKGROUND);
    Some(())
}

pub struct Statistics {
    pub lines: u64,
    pub scrolls: u64,
    pub cycles: u64,
}

pub fn statistics() -> Statistics {
    let [lines, scrolls, glyphs, moves] =
        [&LINES, &SCROLLS, &GLYPH_CYCLES, &SCROLL_CYCLES].map(|count| count.load(Relaxed));
    Statistics { lines, scrolls, cycles: glyphs + moves }
}
