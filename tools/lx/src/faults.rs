use std::arch::global_asm;
use std::ffi::c_int;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};

use crate::signals::{BUS, Context, INSTRUCTION, SEGV, on_signal};

global_asm!(
    ".globl lx_try_read, lx_try_write, lx_gave_up",
    "lx_try_read: movzx eax, byte ptr [rdi]",
    "ret",
    "lx_try_write: mov byte ptr [rdi], sil",
    "xor eax, eax",
    "ret",
    "lx_gave_up: mov eax, -1",
    "ret",
);

unsafe extern "C" {
    fn lx_try_read(from: *const u8) -> c_int;
    fn lx_try_write(to: *mut u8, value: u8) -> c_int;
    fn lx_gave_up();
}

static LAST: AtomicI32 = AtomicI32::new(0);

extern "C" fn skip(signal: c_int, _: *mut u8, context: *mut Context) {
    LAST.store(signal, Relaxed);
    // SAFETY: the kernel gives the state of the interrupted code. Both functions above have no frame, so their caller gets the
    // answer of `lx_gave_up` instead.
    unsafe { (*context).registers[INSTRUCTION] = lx_gave_up as *const () as i64 };
}

pub fn catch() {
    on_signal(SEGV, skip);
    on_signal(BUS, skip);
}

/// What one byte holds, or the signal that reading it raises. Needs `catch`.
pub fn try_read(from: *const u8) -> Result<u8, i32> {
    // SAFETY: a fault ends in `skip`.
    let value = unsafe { lx_try_read(from) };
    u8::try_from(value).map_err(|_| LAST.load(Relaxed))
}

pub fn try_write(to: *mut u8, value: u8) -> Result<(), i32> {
    // SAFETY: as above, and the callers give places in mappings of the probe.
    if unsafe { lx_try_write(to, value) } == 0 { Ok(()) } else { Err(LAST.load(Relaxed)) }
}
