use core::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering::Relaxed};

use draw::{Rect, Surface};
use terminal::{Cell, MOST_COLUMNS, Terminal};

use super::{Window, window_of};
use crate::console;
use crate::desktop::wallpaper;
use crate::linux_calls::processes::CLAUDE_STARTED_MS;
use crate::processes::{Process, has_picture, names};
use crate::{log, timer};

const COLORS: [u32; 16] = [
    0x33FF66, 0xEAEAEA, 0xFF5555, 0xFFE048, 0x44E0FF, 0xFF6CE0, 0x6E9CFF, 0xFF9A3C, 0x9098A0, 0xB6FF4A, 0x2FE0C0,
    0xB98CFF, 0xE8C040, 0xFF7A5C, 0x40C0FF, 0x6CFFB0,
];
const CARET: u32 = COLORS[0];
const UNDER_CARET: u32 = 0x0A0A0A;
const SELECTED: (u32, u32) = (0xFFFFFF, 0x2C66D6);
const BAR: u32 = 0x202428;
const BAR_THUMB: u32 = 0x6A7480;
const WIDTH: i32 = font::WIDTH as i32;
const HEIGHT: i32 = font::HEIGHT as i32;

#[derive(Clone, Copy)]
struct Place {
    x: i32,
    y: i32,
}

fn color(number: u8) -> u32 {
    COLORS[usize::from(number) % COLORS.len()]
}

/// The wallpaper shines through a little.
fn background_at(place: Place) -> u32 {
    const DARK: i32 = 10;
    const PERCENT: i32 = 18;
    let wallpaper = wallpaper::color_at(place.x, place.y);
    let mix = |shift: u32| (DARK + ((wallpaper >> shift & 0xFF) as i32 - DARK) * PERCENT / 100) as u32;
    mix(16) << 16 | mix(8) << 8 | mix(0)
}

fn fill(surface: &mut Surface, place: Place, width: i32, height: i32, color: u32) {
    surface.fill(Rect::new(place.x, place.y, width, height), color);
}

impl Window {
    fn show_row(&self, surface: &mut Surface, start: Place, row: usize) {
        let mut cells = [Cell { glyph: b' ', color: 0, background: None }; MOST_COLUMNS];
        let (columns, selected) = self.look(|terminal| {
            let columns = terminal.size().0;
            cells[..columns].iter_mut().enumerate().for_each(|(column, cell)| *cell = terminal.cell(row, column));
            (columns, terminal.selected(row))
        });
        for (column, cell) in cells[..columns].iter().enumerate() {
            let place = Place { x: start.x + column as i32 * WIDTH, y: start.y };
            if selected.contains(&column) {
                surface.glyph(place.x, place.y, cell.glyph, SELECTED.0, Some(SELECTED.1));
            } else {
                let background = cell.background.map_or_else(|| background_at(place), color);
                surface.glyph(place.x, place.y, cell.glyph, color(cell.color), Some(background));
            }
        }
    }

    fn show_scroll_bar(&self, surface: &mut Surface, start: Place) {
        const THINNEST: i32 = 8;
        const BAR_WIDTH: i32 = 3;
        let ((columns, lines), bar) = self.look(|terminal| (terminal.size(), terminal.scroll_bar()));
        let Some(bar) = bar else { return };
        let place = Place { x: start.x + columns as i32 * WIDTH + 1, y: start.y };
        let height = lines as i32 * HEIGHT;
        fill(surface, place, BAR_WIDTH, height, BAR);
        let thumb = (height * lines as i32 / bar.all_lines as i32).max(THINNEST);
        let kept = (bar.all_lines - lines) as i32;
        let top = (height - thumb) * bar.lines_above as i32 / kept;
        fill(surface, Place { y: place.y + top, ..place }, BAR_WIDTH, thumb, BAR_THUMB);
    }

    fn show_caret(&self, surface: &mut Surface, start: Place) {
        let Some((row, column, glyph)) = self.look(Terminal::caret) else { return };
        let place = Place { x: start.x + column as i32 * WIDTH, y: start.y + row as i32 * HEIGHT };
        let is_dark = (timer::ms() / 1000).is_multiple_of(2);
        if !is_dark {
            surface.glyph(place.x, place.y, glyph, UNDER_CARET, Some(CARET));
        } else {
            surface.glyph(place.x, place.y, glyph, CARET, Some(background_at(place)));
        }
    }
}

/// Switched on from the kernel's command line.
#[unsafe(no_mangle)]
static g_lx_out_log: AtomicI32 = AtomicI32::new(0);

fn since_launch() -> u64 {
    match CLAUDE_STARTED_MS.load(Relaxed) {
        0 => 0,
        started => timer::ms() - started,
    }
}

pub fn watch_for_full_screen(text: &[u8]) {
    const WANTED: &[u8] = b"\x1b[?1049h";
    static SEEN: AtomicUsize = AtomicUsize::new(0);
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    if IS_REPORTED.load(Relaxed) {
        return;
    }
    let mut seen = SEEN.load(Relaxed);
    for &byte in text {
        seen = if byte == WANTED[seen] { seen + 1 } else { usize::from(byte == WANTED[0]) };
        if seen == WANTED.len() {
            IS_REPORTED.store(true, Relaxed);
            return log!(
                "[tui] ALT SCREEN at {} ms since boot -- TIME TO PROMPT {} ms after the last claude launch",
                timer::ms(),
                since_launch()
            );
        }
    }
    SEEN.store(seen, Relaxed);
}

pub fn report_output(process: Process, is_announced: &AtomicBool, text: &[u8]) {
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    if !is_announced.swap(true, Relaxed) {
        log!("[app] a Linux child's stdout is going to the window of pid {}", process.id());
    }
    if g_lx_out_log.load(Relaxed) != 0 {
        console::write(text);
    }
    let is_claude = names(process).path.get().windows(6).any(|part| part == b"claude");
    if is_claude && !text.is_empty() && !IS_REPORTED.swap(true, Relaxed) {
        log!("[claude] FIRST OUTPUT at {} ms since boot ({} ms after launch)", timer::ms(), since_launch());
    }
}

pub fn draw(process: Process, surface: &mut Surface, x: i32, y: i32, is_focused: bool) {
    let window = window_of(process);
    let start = Place { x, y };
    let lines = window.look(|terminal| terminal.size().1);
    (0..lines).for_each(|row| window.show_row(surface, Place { y: y + row as i32 * HEIGHT, ..start }, row));
    window.show_scroll_bar(surface, start);
    if is_focused && !has_picture(process) {
        window.show_caret(surface, start);
    }
}

pub fn has_caret(process: Process) -> bool {
    !has_picture(process) && !window_of(process).look(Terminal::hides_caret)
}
