use core::ffi::c_int;

use capi::export;

use super::{current, own_window};
use crate::bindings::{ECHO, ICANON, ISIG, TCIFLUSH, TCIOFLUSH, TCOFLUSH, app, app_pid_of, termios};
use crate::lock::Lock;
use crate::log;

const TURNS_RETURN_INTO_NEW_LINE: u32 = 0x100;
const SIGNALS: u32 = 0x1;
const WHOLE_LINES: u32 = 0x2;
const SHOWS_TYPED: u32 = 0x8;
const MOST_KEYS: usize = 19;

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
    // SAFETY: the running program stays while it runs.
    let id = unsafe { app_pid_of(current()) };
    log!(
        "[tty] pid {id} set termios: {}, echo {}, signals {}, Return -> {}",
        choose(now.local & WHOLE_LINES != 0, "canonical", "RAW"),
        choose(now.shows_typed(), "on", "off"),
        choose(now.wants_signals(), "on", "off"),
        choose(now.wants_return(), "CR", "NL")
    );
}

fn status(is_done: bool) -> c_int {
    if is_done { 0 } else { -1 }
}

export! {
    fn app_tio_echo() -> c_int { own_window().is_none_or(|window| window.settings.lock().shows_typed()).into() }
    fn app_tcflush(which: c_int) -> c_int {
        let (which, Some(window)) = (which as u32, own_window()) else { return -1 };
        if matches!(which, TCIFLUSH | TCIOFLUSH) {
            window.input.lock().keys.forget_typed();
        }
        status(matches!(which, TCIFLUSH | TCOFLUSH | TCIOFLUSH))
    }
    fn app_tcdrain() -> c_int { status(own_window().is_some()) }
    fn window_wants_signals(program: *mut app) -> c_int {
        super::window(program).is_none_or(|window| window.settings.lock().wants_signals()).into()
    }
}

export! {
    unsafe fn app_termios_get(
        input: *mut u32, output: *mut u32, control: *mut u32, local: *mut u32, keys: *mut u8,
    ) -> c_int {
        let Some(window) = own_window() else { return -1 };
        let settings = *window.settings.lock();
        let numbers = [
            (input, settings.input), (output, settings.output), (control, settings.control), (local, settings.local),
        ];
        for (out, number) in numbers {
            if let Some(out) = out.as_mut() {
                *out = number;
            }
        }
        if let Some(out) = keys.cast::<[u8; MOST_KEYS]>().as_mut() {
            *out = settings.keys;
        }
        0
    }
    unsafe fn app_termios_set(input: u32, output: u32, control: u32, local: u32, keys: *const u8) -> c_int {
        let Some(window) = own_window() else { return -1 };
        let before = *window.settings.lock();
        let keys = keys.cast::<[u8; MOST_KEYS]>().as_ref().copied().unwrap_or(before.keys);
        let now = Settings { input, output, control, local, keys };
        report_change(&before, &now);
        *window.settings.lock() = now;
        0
    }
    unsafe fn app_tcgetattr(out: *mut termios) -> c_int {
        let Some(out) = out.as_mut() else { return -1 };
        let mode = *LINE_MODE.lock();
        *out = mode;
        0
    }
    unsafe fn app_tcsetattr(mode: *const termios) -> c_int {
        let Some(mode) = mode.as_ref().copied() else { return -1 };
        *LINE_MODE.lock() = mode;
        0
    }
}
