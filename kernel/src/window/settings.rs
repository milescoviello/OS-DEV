use core::ffi::c_int;

use super::{own_window, window_of};
use crate::bindings::{ECHO, ICANON, ISIG, TCIFLUSH, TCIOFLUSH, TCOFLUSH, termios};
use crate::lock::Lock;
use crate::log;
use crate::processes::Process;

const TURNS_RETURN_INTO_NEW_LINE: u32 = 0x100;
const SIGNALS: u32 = 0x1;
const WHOLE_LINES: u32 = 0x2;
const SHOWS_TYPED: u32 = 0x8;
const MOST_KEYS: usize = 19;
const FIRST_KEY: usize = 17;
pub const SETTINGS_SIZE: usize = FIRST_KEY + MOST_KEYS;

/// What Linux programs set and read back. Their own editors do the work, so most of it changes nothing here.
#[derive(Clone, Copy)]
pub struct Settings {
    input: u32,
    output: u32,
    control: u32,
    local: u32,
    keys: [u8; MOST_KEYS],
}

impl Settings {
    pub const USUAL: Self = Self {
        input: 0x0500,
        output: 0x0005,
        control: 0x00BF,
        local: 0x8A3B,
        keys: [3, 28, 127, 21, 4, 0, 1, 0, 17, 19, 26, 0, 0, 0, 0, 0, 0, 0, 0],
    };

    pub fn wants_return(&self) -> bool {
        self.input & TURNS_RETURN_INTO_NEW_LINE == 0
    }

    pub fn wants_signals(&self) -> bool {
        self.local & SIGNALS != 0
    }

    pub fn shows_typed(&self) -> bool {
        self.local & SHOWS_TYPED != 0
    }
}

/// The mode of the system's own programs is one for all of them.
static LINE_MODE: Lock<termios> =
    Lock::new(termios { c_lflag: ICANON | ECHO | ISIG, c_cc: [3, 4, 0x7F, 0x15, 0, 0, 0, 0] });

pub fn reads_lines() -> bool {
    LINE_MODE.lock().c_lflag & ICANON != 0
}

pub fn shows_keys() -> bool {
    LINE_MODE.lock().c_lflag & ECHO != 0
}

fn report_change(before: &Settings, now: &Settings) {
    const REPORTED: u32 = WHOLE_LINES | SHOWS_TYPED | SIGNALS;
    let is_new = (before.input ^ now.input) & TURNS_RETURN_INTO_NEW_LINE | (before.local ^ now.local) & REPORTED;
    if is_new == 0 {
        return;
    }
    let choose = |is_first: bool, first: &'static str, second: &'static str| if is_first { first } else { second };
    let id = Process::current().map_or(0, Process::id);
    log!(
        "[tty] pid {id} set termios: {}, echo {}, signals {}, Return -> {}",
        choose(now.local & WHOLE_LINES != 0, "canonical", "RAW"),
        choose(now.shows_typed(), "on", "off"),
        choose(now.wants_signals(), "on", "off"),
        choose(now.wants_return(), "CR", "NL")
    );
}

pub fn line_mode() -> termios {
    *LINE_MODE.lock()
}

pub fn set_line_mode(mode: termios) {
    *LINE_MODE.lock() = mode;
}

pub fn wants_signals(process: Process) -> bool {
    window_of(process).settings.lock().wants_signals()
}

fn status(is_done: bool) -> c_int {
    if is_done { 0 } else { -1 }
}

pub fn tcflush(which: c_int) -> c_int {
    let (which, Some(window)) = (which as u32, own_window()) else { return -1 };
    if matches!(which, TCIFLUSH | TCIOFLUSH) {
        window.input.lock().keys.forget_typed();
    }
    status(matches!(which, TCIFLUSH | TCOFLUSH | TCIOFLUSH))
}

pub fn tcdrain() -> c_int {
    status(own_window().is_some())
}

pub fn for_linux(process: Process) -> [u8; SETTINGS_SIZE] {
    let Settings { input, output, control, local, keys } = *window_of(process).settings.lock();
    let mut bytes = [0; SETTINGS_SIZE];
    for (place, word) in bytes.as_chunks_mut().0.iter_mut().zip([input, output, control, local]) {
        *place = word.to_le_bytes();
    }
    bytes[FIRST_KEY..].copy_from_slice(&keys);
    bytes
}

pub fn set_for_linux(process: Process, bytes: &[u8; SETTINGS_SIZE]) {
    let window = window_of(process);
    let before = *window.settings.lock();
    let mut now = before;
    let words = [&mut now.input, &mut now.output, &mut now.control, &mut now.local];
    for (word, bytes) in words.into_iter().zip(bytes.as_chunks().0) {
        *word = u32::from_le_bytes(*bytes);
    }
    now.keys.copy_from_slice(&bytes[FIRST_KEY..]);
    report_change(&before, &now);
    *window.settings.lock() = now;
}
