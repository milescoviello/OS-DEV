use core::ffi::c_int;

use super::{own_window, window_of};
use crate::ipc::terminal::settings::Settings;
use crate::lock::Lock;
use crate::log;
use crate::processes::Process;
use abi::{ECHO, ICANON, ISIG, TCIFLUSH, TCIOFLUSH, TCOFLUSH, termios};

static LINE_MODE: Lock<termios> =
    Lock::new(termios { c_lflag: ICANON | ECHO | ISIG, c_cc: [3, 4, 0x7F, 0x15, 0, 0, 0, 0] });

pub fn reads_lines() -> bool {
    LINE_MODE.lock().c_lflag & ICANON != 0
}

pub fn shows_keys() -> bool {
    LINE_MODE.lock().c_lflag & ECHO != 0
}

fn report_change(before: &Settings, now: &Settings) {
    let shown = |settings: &Settings| (settings.modes(), settings.wants_return());
    if shown(before) == shown(now) {
        return;
    }
    let choose = |is_first: bool, first: &'static str, second: &'static str| if is_first { first } else { second };
    let id = Process::current().map_or(0, Process::id);
    log!(
        "[tty] pid {id} set termios: {}, echo {}, signals {}, Return -> {}",
        choose(now.reads_lines(), "canonical", "RAW"),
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

pub fn for_linux(process: Process) -> Settings {
    *window_of(process).settings.lock()
}

pub fn set_for_linux(process: Process, settings: Settings) {
    let before = core::mem::replace(&mut *window_of(process).settings.lock(), settings);
    report_change(&before, &settings);
}
