use core::ffi::{CStr, c_char, c_int, c_ulong};
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

use capi::export;
use terminal::{Cell, MOST_COLUMNS, Terminal};

use super::{Window, window};
use crate::bindings::{
    app, app_exe_str, app_is_gfx, app_pid_of, console_write_n, desktop_wallpaper_sample, fb_fill_rect, fb_glyph,
    g_lx_out_log,
};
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
    // SAFETY: takes plain numbers.
    let wallpaper = unsafe { desktop_wallpaper_sample(place.x, place.y) };
    let mix = |shift: u32| (DARK + ((wallpaper >> shift & 0xFF) as i32 - DARK) * PERCENT / 100) as u32;
    mix(16) << 16 | mix(8) << 8 | mix(0)
}

fn draw(place: Place, glyph: u8, color: u32, background: u32) {
    // SAFETY: takes plain numbers, and drawing stays inside the screen.
    unsafe { fb_glyph(place.x, place.y, glyph.cast_signed(), color, background) };
}

fn fill(place: Place, width: i32, height: i32, color: u32) {
    // SAFETY: as in `draw`.
    unsafe { fb_fill_rect(place.x, place.y, width, height, color) };
}

impl Window {
    fn show_row(&self, start: Place, row: usize) {
        let mut cells = [Cell { glyph: b' ', color: 0, background: None }; MOST_COLUMNS];
        let (columns, selected) = self.look(|terminal| {
            let columns = terminal.size().0;
            cells[..columns].iter_mut().enumerate().for_each(|(column, cell)| *cell = terminal.cell(row, column));
            (columns, terminal.selected(row))
        });
        for (column, cell) in cells[..columns].iter().enumerate() {
            let place = Place { x: start.x + column as i32 * WIDTH, y: start.y };
            if selected.contains(&column) {
                draw(place, cell.glyph, SELECTED.0, SELECTED.1);
            } else {
                let background = cell.background.map_or_else(|| background_at(place), color);
                draw(place, cell.glyph, color(cell.color), background);
            }
        }
    }

    fn show_scroll_bar(&self, start: Place) {
        const THINNEST: i32 = 8;
        const BAR_WIDTH: i32 = 3;
        let ((columns, lines), bar) = self.look(|terminal| (terminal.size(), terminal.scroll_bar()));
        let Some(bar) = bar else { return };
        let place = Place { x: start.x + columns as i32 * WIDTH + 1, y: start.y };
        let height = lines as i32 * HEIGHT;
        fill(place, BAR_WIDTH, height, BAR);
        let thumb = (height * lines as i32 / bar.all_lines as i32).max(THINNEST);
        let kept = (bar.all_lines - lines) as i32;
        let top = (height - thumb) * bar.lines_above as i32 / kept;
        fill(Place { y: place.y + top, ..place }, BAR_WIDTH, thumb, BAR_THUMB);
    }

    fn show_caret(&self, start: Place) {
        let Some((row, column, glyph)) = self.look(Terminal::caret) else { return };
        let place = Place { x: start.x + column as i32 * WIDTH, y: start.y + row as i32 * HEIGHT };
        let is_dark = (timer::ms() / 1000).is_multiple_of(2);
        if !is_dark {
            draw(place, glyph, UNDER_CARET, CARET);
        } else {
            draw(place, glyph, CARET, background_at(place));
        }
    }
}

/// C counts the time when it starts the program.
fn since_launch() -> u64 {
    unsafe extern "C" {
        static g_claude_exec_ms: AtomicU64;
    }
    // SAFETY: `AtomicU64` has the layout of C's `unsigned long`.
    match unsafe { g_claude_exec_ms.load(Relaxed) } {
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

pub fn report_output(program: *mut app, is_announced: &AtomicBool, text: &[u8]) {
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    // SAFETY: the caller's process is on the table, and its path is a C string.
    let (id, path) = unsafe { (app_pid_of(program), CStr::from_ptr(app_exe_str(program)).to_bytes()) };
    if !is_announced.swap(true, Relaxed) {
        log!("[app] a Linux child's stdout is going to the window of pid {id}");
    }
    // SAFETY: a switch from the kernel's command line, and the text is as long as the size passed with it.
    unsafe {
        if g_lx_out_log != 0 {
            console_write_n(text.as_ptr().cast::<c_char>(), text.len() as c_ulong);
        }
    }
    let is_claude = path.windows(6).any(|part| part == b"claude");
    if is_claude && !text.is_empty() && !IS_REPORTED.swap(true, Relaxed) {
        log!("[claude] FIRST OUTPUT at {} ms since boot ({} ms after launch)", timer::ms(), since_launch());
    }
}

export! {
    fn app_render(program: *mut app, x: c_int, y: c_int, is_focused: c_int) {
        let Some(window) = window(program) else { return };
        let start = Place { x, y };
        let lines = window.look(|terminal| terminal.size().1);
        (0..lines).for_each(|row| window.show_row(Place { y: y + row as i32 * HEIGHT, ..start }, row));
        window.show_scroll_bar(start);
        // SAFETY: the window manager's process is on the table.
        if is_focused != 0 && unsafe { app_is_gfx(program) } == 0 {
            window.show_caret(start);
        }
    }
    fn app_shows_caret(program: *mut app) -> c_int {
        // SAFETY: as above.
        let has_picture = unsafe { app_is_gfx(program) } != 0;
        (!has_picture && window(program).is_some_and(|window| !window.look(Terminal::hides_caret))).into()
    }
}
