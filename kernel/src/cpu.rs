mod fault;
mod fpu;
mod gdb;
mod gfni;
mod interrupt;
mod io_apic;
mod msi;
mod pic;
mod ring3;
mod segments;
mod vectors;

use core::arch::asm;

pub use interrupt::{install_line, is_from_ring_3};

pub const MOST_CPUS: usize = 16;

pub fn this() -> usize {
    // SAFETY: only reads which CPU runs this.
    let cpu = unsafe { crate::bindings::smp_current_cpu() };
    cpu as usize % MOST_CPUS
}

pub fn halt() -> ! {
    loop {
        // SAFETY: this CPU stops here for good.
        unsafe { asm!("cli", "hlt", options(nomem, nostack)) }
    }
}

pub fn time_stamp() -> u64 {
    // SAFETY: the counter is on every x86-64 CPU, and reading it changes nothing.
    unsafe { core::arch::x86_64::_rdtsc() }
}

pub fn faulting_address() -> u64 {
    let address;
    // SAFETY: only reads the register.
    unsafe { asm!("mov {}, cr2", out(reg) address, options(nomem, nostack, preserves_flags)) };
    address
}
