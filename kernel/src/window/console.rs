use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use capi::export;
use terminal::keys::sequence_of;

use super::{Window, current, own_window, window};
use crate::bindings::{app, app_out_to_of, app_pid_of, g_lx_keytrace};
use crate::log;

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

pub fn read_waiting_keys(program: *mut app, out: &mut [u8]) -> Option<usize> {
    let (Some(own), Some(shown)) = (window(program), window(shown_in(program))) else { return Some(0) };
    let mut keys = [0; 8];
    let keys = &mut keys[..out.len().min(8)];
    if keys.is_empty() {
        return Some(0);
    }
    let len = own.take_sequence(keys).or_else(|| Some(own.read_key(program, shown.take_key()?, keys)))?;
    out[..len].copy_from_slice(&keys[..len]);
    Some(len)
}

pub fn waiting_keys(program: *mut app) -> usize {
    window(shown_in(program)).map_or(0, |window| window.input.lock().keys.len())
}

export! {
    fn app_console_nread() -> c_long { waiting_keys(current()) as c_long }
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
}
