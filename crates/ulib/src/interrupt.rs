use core::arch::naked_asm;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::bindings::{SYS_signal, SYS_sigreturn};
use crate::calls::call;

static IS_PENDING: AtomicBool = AtomicBool::new(false);

extern "C" fn note(_signal: i32) {
    IS_PENDING.store(true, Relaxed);
}

#[unsafe(naked)]
extern "C" fn leave() -> ! {
    naked_asm!("mov eax, {}", "int 0x80", const SYS_sigreturn)
}

/// From now on, Ctrl-C does not end the program.
pub fn catch() {
    const INTERRUPT: u64 = 2;
    let handler = (note as extern "C" fn(i32)) as usize as u64;
    let leave = (leave as extern "C" fn() -> !) as usize as u64;
    // SAFETY: the handler only stores a flag, and returns into the code that ends it.
    unsafe { call(SYS_signal, [INTERRUPT, handler, leave, 0, 0, 0]) };
}

pub fn is_pending() -> bool {
    IS_PENDING.load(Relaxed)
}

pub fn take() -> bool {
    IS_PENDING.swap(false, Relaxed)
}
