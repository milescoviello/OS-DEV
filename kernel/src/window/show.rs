use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use draw::{Rect, Surface};
use terminal::{Cell, MOST_COLUMNS, MOST_LINES, Terminal};

use super::{Window, window_of};
use crate::console;
use crate::linux_calls::execute::CLAUDE_STARTED_MS;
use crate::processes::{Process, has_picture, names};
use crate::{log, timer};

const COLORS: [u32; 16] = [
    0xE4E1EC, 0xFFFFFF, 0xF0717F, 0xEBCB7A, 0x7FD1E0, 0xE59BD8, 0x86A8F7, 0xF2A46B, 0x8A8798, 0x8FD694, 0x6FD3B8,
    0xB69CFF, 0xF0D68A, 0xFF8F7D, 0x6FC1FF, 0xA8E6B5,
];
const BACKGROUND: u32 = desktop::colors::WINDOW;
const CARET: u32 = desktop::colors::ACCENT;
const SELECTED: (u32, u32) = (0xFFFFFF, 0x4A3F70);
const BAR: u32 = desktop::colors::FIELD;
const BAR_THUMB: u32 = desktop::colors::FAINT_TEXT;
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

fn fill(surface: &mut Surface, place: Place, width: i32, height: i32, color: u32) {
    surface.fill(Rect::new(place.x, place.y, width, height), color);
}

fn is_caret_light() -> bool {
    !(timer::ms() / 1000).is_multiple_of(2)
}

#[derive(Clone, Copy)]
struct Hash(u64);

impl Hash {
    const START: Self = Self(0xCBF2_9CE4_8422_2325);

    fn add(&mut self, value: u64) {
        self.0 = (self.0 ^ value).wrapping_mul(0x0100_0000_01B3).rotate_left(23);
    }
}

pub struct Found([u64; MOST_LINES + 1]);

impl Found {
    pub const NOTHING: Self = Self([0; MOST_LINES + 1]);
}

fn found_in(terminal: &Terminal) -> Found {
    let (mut found, (columns, lines)) = (Found::NOTHING, terminal.size());
    let caret = terminal.caret();
    for (row, found) in found.0[..lines].iter_mut().enumerate() {
        let mut hash = Hash::START;
        for column in 0..columns {
            let Cell { glyph, color, background } = terminal.cell(row, column);
            hash.add(
                u64::from(glyph) << 16 | u64::from(color) << 8 | u64::from(background.map_or(0xFF, |color| color & 15)),
            );
        }
        let selected = terminal.selected(row);
        hash.add((selected.start << 16 | selected.end) as u64);
        if let Some((_, column, _)) = caret.filter(|caret| caret.0 == row) {
            hash.add((column << 1) as u64 | u64::from(is_caret_light()) | 1 << 32);
        }
        *found = hash.0;
    }
    let mut beside = Hash::START;
    [columns, lines].into_iter().for_each(|size| beside.add(size as u64));
    if let Some(bar) = terminal.scroll_bar() {
        [bar.lines_above, bar.all_lines].into_iter().for_each(|lines| beside.add(lines as u64));
    }
    found.0[MOST_LINES] = beside.0;
    found
}

pub fn take_changed_rows(process: Process) -> Option<[i32; 2]> {
    let window = window_of(process);
    let found = window.look(found_in);
    let before = core::mem::replace(&mut *window.found.lock(), Found(found.0));
    let is_changed = |row: &usize| found.0[*row] != before.0[*row];
    let last = (0..MOST_LINES).rev().find(is_changed);
    if is_changed(&MOST_LINES) {
        return Some([0, MOST_LINES as i32 - 1]);
    }
    let first = (0..MOST_LINES).find(is_changed)?;
    Some([first as i32, last? as i32])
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
                surface.cell(place.x, place.y, cell.glyph, SELECTED.0, SELECTED.1);
            } else {
                let background = cell.background.map_or(BACKGROUND, color);
                surface.cell(place.x, place.y, cell.glyph, color(cell.color), background);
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
        if is_caret_light() {
            surface.cell(place.x, place.y, glyph, BACKGROUND, CARET);
        } else {
            surface.cell(place.x, place.y, glyph, CARET, BACKGROUND);
        }
    }
}

pub static LOGS_OUTPUT: AtomicBool = AtomicBool::new(false);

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
    if LOGS_OUTPUT.load(Relaxed) {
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
    for row in 0..lines {
        let place = Place { y: y + row as i32 * HEIGHT, ..start };
        if surface.sees(Rect::new(x, place.y, MOST_COLUMNS as i32 * WIDTH, HEIGHT)) {
            window.show_row(surface, place, row);
        }
    }
    window.show_scroll_bar(surface, start);
    if is_focused && !has_picture(process) {
        window.show_caret(surface, start);
    }
}

pub fn has_caret(process: Process) -> bool {
    !has_picture(process) && !window_of(process).look(Terminal::hides_caret)
}
