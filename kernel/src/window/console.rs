use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use capi::export;
use terminal::keys::sequence_of;

use super::{Window, current, own_window, window};
use crate::bindings::{APP_FD_EAGAIN, app, app_is_killed, app_out_to_of, app_pid_of, g_lx_keytrace};
use crate::{log, task};

const LOOK_AGAIN_MS: u64 = 10;

/// A process that a shell started reads and writes in the window of that shell.
fn shown_in(program: *mut app) -> *mut app {
    // SAFETY: the caller's process is on the table.
    let other = unsafe { app_out_to_of(program) };
    if other.is_null() { program } else { other }
}

fn report_key(program: *mut app, key: u8) {
    const MOST_REPORTS: u32 = 64;
    static REPORTS: AtomicU32 = AtomicU32::new(0);
    // SAFETY: a switch from the kernel's command line.
    if unsafe { g_lx_keytrace } == 0 || REPORTS.fetch_add(1, Relaxed) >= MOST_REPORTS {
        return;
    }
    let name = match key {
        b'\r' => " (CR)",
        b'\n' => " (LF)",
        _ => "",
    };
    // SAFETY: the caller's process is on the table.
    log!("[keys] pid {} reads {key:#04x}{name}", unsafe { app_pid_of(program) });
}

impl Window {
    fn take_sequence(&self, out: &mut [u8]) -> Option<usize> {
        let mut input = self.input.lock();
        let len = input.sequence.len().min(out.len());
        out[..len].copy_from_slice(&input.sequence[..len]);
        input.sequence = &input.sequence[len..];
        (len > 0).then_some(len)
    }

    fn read_key(&self, program: *mut app, key: u8, out: &mut [u8]) -> usize {
        if let Some(sequence) = sequence_of(key) {
            self.input.lock().sequence = sequence;
            return self.take_sequence(out).unwrap_or(0);
        }
        let settings = *self.settings.lock();
        let key = if key == b'\n' && settings.wants_return() { b'\r' } else { key };
        report_key(program, key);
        out[0] = key;
        let shown = if key == b'\r' { b'\n' } else { key };
        if settings.shows_typed() && shown_in(program) == program && (shown >= b' ' || matches!(shown, b'\n' | b'\t')) {
            self.write(program, &[shown]);
        }
        1
    }
}

fn read(program: *mut app, out: &mut [u8], waits: bool) -> Option<c_long> {
    let (own, shown) = (window(program)?, window(shown_in(program))?);
    let mut copy = [0; 8];
    let room = out.len().min(copy.len());
    if room == 0 {
        return Some(0);
    }
    let len = loop {
        if let Some(len) = own.take_sequence(&mut copy[..room]) {
            break len;
        }
        if let Some(key) = shown.take_key() {
            break own.read_key(program, key, &mut copy[..room]);
        }
        if !waits {
            return Some(APP_FD_EAGAIN.into());
        }
        // SAFETY: the caller's process is on the table.
        if unsafe { app_is_killed(program) } != 0 {
            return Some(0);
        }
        task::sleep_ms(LOOK_AGAIN_MS);
    };
    out[..len].copy_from_slice(&copy[..len]);
    Some(len as c_long)
}

export! {
    fn app_console_nread() -> c_long {
        window(shown_in(current())).map_or(0, |window| window.input.lock().keys.len()) as c_long
    }
}

export! {
    unsafe fn app_console_size(columns: *mut c_int, lines: *mut c_int) -> c_int {
        let Some(window) = own_window().and_then(|_| window(shown_in(current()))) else { return 0 };
        let size = window.look(|terminal| terminal.size());
        for (out, count) in [(columns, size.0), (lines, size.1)] {
            if let Some(out) = out.as_mut() {
                *out = count as c_int;
            }
        }
        1
    }
    unsafe fn window_read(program: *mut app, out: *mut core::ffi::c_void, size: u64, waits: c_int) -> c_long {
        read(program, core::slice::from_raw_parts_mut(out.cast(), size as usize), waits != 0).unwrap_or(0)
    }
}
