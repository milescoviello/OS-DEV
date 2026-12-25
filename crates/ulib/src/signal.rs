use core::arch::naked_asm;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use crate::bindings::{SA_ONSTACK, SA_SIGINFO, SYS_sigaction, SYS_signal, SYS_sigreturn};
use crate::calls::ask;

const COUNT: usize = 64;
static SEEN: [AtomicU32; COUNT] = [const { AtomicU32::new(0) }; COUNT];

#[repr(C)]
pub struct Details {
    pub signal: i32,
    pub origin: i32,
    pub address: u64,
    pub value: u64,
}

#[repr(C)]
pub struct Interrupted {
    pub other_registers: [u64; 15],
    pub vector: u64,
    pub error: u64,
    pub instruction: u64,
    pub code_segment: u64,
    pub flags: u64,
    pub stack: u64,
    pub stack_segment: u64,
}

/// It runs between any two instructions of the program, so it must not take a lock or use the heap.
pub type Handler = extern "C" fn(i32, &Details, &Interrupted);

#[unsafe(naked)]
extern "C" fn back_to_program() {
    naked_asm!("mov eax, {call}", "int 0x80", "ud2", call = const SYS_sigreturn)
}

extern "C" fn count(signal: i32) {
    if let Some(seen) = usize::try_from(signal).ok().and_then(|signal| SEEN.get(signal)) {
        seen.fetch_add(1, Relaxed);
    }
}

pub fn watch(signal: u32) -> bool {
    let handler = count as extern "C" fn(i32);
    ask(SYS_signal, [signal.into(), handler as usize as u64, back_to_program as *const () as u64]) >= 0
}

pub fn seen(signal: u32) -> u32 {
    SEEN[signal as usize % COUNT].load(Relaxed)
}

pub fn use_default(signal: u32) {
    ask(SYS_signal, [signal.into(), 0, back_to_program as *const () as u64]);
}

pub fn handle(signal: u32, is_on_signal_stack: bool, handler: Handler) -> bool {
    let flags = if is_on_signal_stack { SA_SIGINFO | SA_ONSTACK } else { SA_SIGINFO };
    ask(SYS_sigaction, [signal.into(), handler as usize as u64, back_to_program as *const () as u64, flags.into()]) >= 0
}
