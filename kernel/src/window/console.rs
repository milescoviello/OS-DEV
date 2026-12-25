use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering::Relaxed};

use capi::export;
use terminal::keys::sequence_of;

use super::{Window, window_of};
use crate::log;
use crate::processes::Process;

#[unsafe(no_mangle)]
static g_lx_keytrace: AtomicI32 = AtomicI32::new(0);

/// A process that a shell started reads and writes in the window of that shell.
fn shown_in(process: Process) -> Process {
    process.shown_in().unwrap_or(process)
}

fn report_key(process: Process, key: u8) {
    const MOST_REPORTS: u32 = 64;
    static REPORTS: AtomicU32 = AtomicU32::new(0);
    if g_lx_keytrace.load(Relaxed) == 0 || REPORTS.fetch_add(1, Relaxed) >= MOST_REPORTS {
        return;
    }
    let name = match key {
        b'\r' => " (CR)",
        b'\n' => " (LF)",
        _ => "",
    };
    log!("[keys] pid {} reads {key:#04x}{name}", process.id());
}

impl Window {
    fn take_sequence(&self, out: &mut [u8]) -> Option<usize> {
        let mut input = self.input.lock();
        let len = input.sequence.len().min(out.len());
        out[..len].copy_from_slice(&input.sequence[..len]);
        input.sequence = &input.sequence[len..];
        (len > 0).then_some(len)
    }

    fn read_key(&self, process: Process, key: u8, out: &mut [u8]) -> usize {
        if let Some(sequence) = sequence_of(key) {
            self.input.lock().sequence = sequence;
            return self.take_sequence(out).unwrap_or(0);
        }
        let settings = *self.settings.lock();
        let key = if key == b'\n' && settings.wants_return() { b'\r' } else { key };
        report_key(process, key);
        out[0] = key;
        let shown = if key == b'\r' { b'\n' } else { key };
        if settings.shows_typed() && shown_in(process) == process && (shown >= b' ' || matches!(shown, b'\n' | b'\t')) {
            self.write(process, &[shown]);
        }
        1
    }
}

pub fn read_waiting_keys(process: Process, out: &mut [u8]) -> Option<usize> {
    let (own, shown) = (window_of(process), window_of(shown_in(process)));
    let mut keys = [0; 8];
    let keys = &mut keys[..out.len().min(8)];
    if keys.is_empty() {
        return Some(0);
    }
    let len = own.take_sequence(keys).or_else(|| Some(own.read_key(process, shown.take_key()?, keys)))?;
    out[..len].copy_from_slice(&keys[..len]);
    Some(len)
}

pub fn waiting_keys(process: Process) -> usize {
    window_of(shown_in(process)).input.lock().keys.len()
}

export! {
    fn app_console_nread() -> c_long { Process::current().map_or(0, waiting_keys) as c_long }
}

export! {
    unsafe fn app_console_size(columns: *mut c_int, lines: *mut c_int) -> c_int {
        let Some(window) = Process::current().map(|process| window_of(shown_in(process))) else { return 0 };
        let size = window.look(|terminal| terminal.size());
        for (out, count) in [(columns, size.0), (lines, size.1)] {
            if let Some(out) = out.as_mut() {
                *out = count as c_int;
            }
        }
        1
    }
}
