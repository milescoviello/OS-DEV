use core::ffi::{CStr, c_char, c_int};
use core::fmt::{self, Write};
use core::hint::spin_loop;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU8, AtomicU32, AtomicUsize, Ordering::*};

use capi::export;

mod selftest;

use crate::bindings::{fbcon_putc, task_current_id};
use crate::{printf, serial, text_screen};

const LOG_SIZE: usize = 65536;
const NOBODY: i32 = -1;

/// A fault handler runs with interrupts off, so a lock holder it interrupted on its own core can never finish. After
/// this many tries the text is printed anyway: mixed lines are better than a lost fault report.
const MOST_TRIES: u32 = 40_000_000;

static IS_HELD: AtomicBool = AtomicBool::new(false);
static HOLDER: AtomicI32 = AtomicI32::new(NOBODY);
static IS_PANICKING: AtomicBool = AtomicBool::new(false);
static PANIC_LOCK_TRIES: AtomicU32 = AtomicU32::new(0);

static USES_FRAMEBUFFER: AtomicBool = AtomicBool::new(false);
static DESKTOP_OWNS_SCREEN: AtomicBool = AtomicBool::new(false);

static LOG: [AtomicU8; LOG_SIZE] = [const { AtomicU8::new(0) }; LOG_SIZE];
static LOGGED: AtomicU32 = AtomicU32::new(0);

static CAPTURE: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());
static CAPTURE_ROOM: AtomicUsize = AtomicUsize::new(0);
static CAPTURED: AtomicUsize = AtomicUsize::new(0);

/// The holder is a task, not a core, so that interrupts can stay on: a line takes about 7 ms to send, and a handler
/// that interrupts the holder counts as the holder.
struct Turn {
    is_holder: bool,
}

impl Turn {
    fn take() -> Self {
        if IS_PANICKING.load(Relaxed) {
            PANIC_LOCK_TRIES.fetch_add(1, Relaxed);
            return Self { is_holder: false };
        }
        // SAFETY: only reads which task runs here.
        let task = unsafe { task_current_id() };
        if HOLDER.load(Relaxed) == task && IS_HELD.load(Relaxed) {
            return Self { is_holder: false };
        }
        let is_holder = (0..MOST_TRIES).any(|_| {
            let is_free = !IS_HELD.swap(true, Acquire);
            if !is_free {
                spin_loop();
            }
            is_free
        });
        if is_holder {
            HOLDER.store(task, Relaxed);
        }
        Self { is_holder }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if self.is_holder {
            HOLDER.store(NOBODY, Relaxed);
            IS_HELD.store(false, Release);
        }
    }
}

impl Write for Turn {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        text.bytes().for_each(put);
        Ok(())
    }
}

fn log(byte: u8) {
    let index = LOGGED.fetch_add(1, Relaxed) as usize;
    LOG[index % LOG_SIZE].store(byte, Relaxed);
}

fn capture(byte: u8) {
    let start = CAPTURE.load(Acquire);
    let len = CAPTURED.load(Relaxed);
    if !start.is_null() && len + 1 < CAPTURE_ROOM.load(Relaxed) {
        // SAFETY: `console_capture_begin` was given this much room, and it stays valid until `console_capture_end`.
        unsafe { start.add(len).write(byte) };
        CAPTURED.store(len + 1, Relaxed);
    }
}

fn put(byte: u8) {
    if !USES_FRAMEBUFFER.load(Relaxed) {
        text_screen::put(byte);
    } else if !DESKTOP_OWNS_SCREEN.load(Relaxed) {
        // SAFETY: takes a plain byte.
        unsafe { fbcon_putc(byte.cast_signed()) };
    }
    log(byte);
    capture(byte);
    if byte == b'\n' {
        serial::put(b'\r');
    }
    serial::put(byte);
}

pub fn print(arguments: fmt::Arguments) {
    let _ = Turn::take().write_fmt(arguments);
}

#[macro_export]
macro_rules! log {
    ($($arguments:tt)*) => {
        $crate::console::print(format_args!("{}\n", format_args!($($arguments)*)))
    };
}

/// The copy is one byte shorter than `room`, for the zero that C callers expect.
fn recent(room: usize) -> impl Iterator<Item = u8> {
    let end = LOGGED.load(Relaxed) as usize;
    let len = end.min(LOG_SIZE).min(room.saturating_sub(1));
    (end - len..end).map(|index| LOG[index % LOG_SIZE].load(Relaxed))
}

pub fn start_panic() {
    IS_PANICKING.store(true, Relaxed);
}

pub fn is_panicking() -> bool {
    IS_PANICKING.load(Relaxed)
}

pub fn refused_turns() -> u32 {
    PANIC_LOCK_TRIES.load(Relaxed)
}

pub fn show_on_screen() {
    DESKTOP_OWNS_SCREEN.store(false, Relaxed);
}

/// # Safety
/// `format` is a C string, and the arguments are of the types it names.
#[cfg_attr(not(test), unsafe(no_mangle))]
pub unsafe extern "C" fn kprintf(format: *const c_char, mut arguments: ...) {
    let _turn = Turn::take();
    // SAFETY: passed on to the caller.
    unsafe { printf::format(CStr::from_ptr(format).to_bytes(), &mut arguments, &mut put) }
}

const _: [unsafe extern "C" fn(*const c_char, ...); 2] = [kprintf, crate::bindings::kprintf];

export! {
    fn console_init() {
        serial::start();
        text_screen::start();
    }
    fn console_enable_gfx() { USES_FRAMEBUFFER.store(true, Relaxed) }
    fn console_gfx_release() { DESKTOP_OWNS_SCREEN.store(true, Relaxed) }
    fn console_in_panic() -> c_int { is_panicking().into() }
    fn console_capture_end() -> c_int {
        CAPTURE.store(core::ptr::null_mut(), Release);
        CAPTURED.load(Relaxed) as c_int
    }
}

export! {
    unsafe fn console_write(text: *const c_char) {
        let _turn = Turn::take();
        CStr::from_ptr(text).to_bytes().iter().copied().for_each(put);
    }
    unsafe fn console_write_n(text: *const c_char, len: u64) {
        let _turn = Turn::take();
        capi::memory::slice(text.cast(), len as usize).iter().copied().for_each(put);
    }
    unsafe fn console_capture_begin(start: *mut c_char, room: c_int) {
        CAPTURED.store(0, Relaxed);
        CAPTURE_ROOM.store(usize::try_from(room).unwrap_or(0), Relaxed);
        CAPTURE.store(start.cast(), Release);
    }
    unsafe fn klog_copy(out: *mut c_char, room: c_int) -> c_int {
        let room = usize::try_from(room).unwrap_or(0);
        if out.is_null() || room <= 1 {
            return 0;
        }
        let mut len = 0;
        for byte in recent(room) {
            out.add(len).write(byte.cast_signed());
            len += 1;
        }
        out.add(len).write(0);
        len as c_int
    }
    unsafe fn klog_write(text: *const c_char, len: c_int) {
        let text = capi::memory::slice(text.cast(), usize::try_from(len).unwrap_or(0));
        text.iter().copied().for_each(log);
        if text.last() != Some(&b'\n') {
            log(b'\n');
        }
    }
}
