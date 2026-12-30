mod bytes;
pub mod fault;
pub mod fpu;
pub mod gdb;
mod gfni;
mod guards;
pub mod hardware_watch;
pub mod interrupt;
pub mod io_apic;
pub mod local_apic;
pub mod lockup;
pub mod msi;
mod pic;
mod registers;
mod ring3;
pub mod segments;
pub mod start;
mod vectors;

use core::arch::asm;
use core::arch::x86_64::__cpuid;
use core::sync::atomic::{AtomicI32, Ordering::*};

pub use guards::{Guards, turn_on_guards, write_anywhere};
pub use interrupt::{
    Handler, install_line, is_from_ring_3, is_on_io_apic as is_line_on_io_apic, move_isa_line_to_io_apic,
    move_pci_line_to_io_apic,
};
pub use pic::{mask as mask_line, unmask as unmask_line};
pub use registers::Registers;

pub const MOST_CPUS: usize = 16;

static COUNT: AtomicI32 = AtomicI32::new(1);

#[cfg(test)]
pub static TEST_CPU: AtomicI32 = AtomicI32::new(0);
/// The tests of tasks and of what tasks wait for share the same CPUs.
#[cfg(test)]
pub static TEST_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub fn this() -> usize {
    TEST_CPU.load(Relaxed) as usize
}

#[cfg(not(test))]
pub fn this() -> usize {
    segments::loaded_cpu().unwrap_or(0)
}

#[cfg(test)]
pub fn set_test_count(count: i32) {
    COUNT.store(count, Relaxed);
}

pub fn count() -> usize {
    COUNT.load(Acquire) as usize
}

/// # Safety
/// The CPU has the register.
#[cfg(not(test))]
pub unsafe fn read_register(number: u32) -> u64 {
    let (low, high): (u32, u32);
    // SAFETY: passed on to the caller.
    unsafe { asm!("rdmsr", in("ecx") number, out("eax") low, out("edx") high, options(nomem, nostack)) };
    u64::from(high) << 32 | u64::from(low)
}

/// # Safety
/// The CPU has the register, and `value` keeps the kernel running.
#[cfg(not(test))]
pub unsafe fn write_register(number: u32, value: u64) {
    // SAFETY: passed on to the caller.
    unsafe {
        asm!("wrmsr", in("ecx") number, in("eax") value as u32, in("edx") (value >> 32) as u32, options(nostack))
    };
}

#[cfg(test)]
pub unsafe fn read_register(_: u32) -> u64 {
    0
}

#[cfg(test)]
pub unsafe fn write_register(_: u32, _: u64) {}

/// Firmware leaves the memory of a display uncached, and each pixel crosses the bus alone then: a whole picture took 63 ms
/// on a Haswell laptop.
pub fn allow_combined_writes() {
    const MEMORY_TYPES: u32 = 0x277;
    const USUAL_BUT_THE_SECOND: u64 = 0x0007_0406_0007_0106;
    // SAFETY: no page has the bit of the second type yet, and the others stay as they are.
    unsafe { write_register(MEMORY_TYPES, USUAL_BUT_THE_SECOND) };
}

pub fn enable_interrupts() {
    // SAFETY: the vectors are filled in before the first caller.
    unsafe { asm!("sti", options(nomem, nostack)) };
}

pub fn wait_for_interrupt() {
    // SAFETY: as above, and the timer interrupt ends the wait.
    unsafe { asm!("sti", "hlt", options(nomem, nostack)) };
}

pub fn breakpoint() {
    // SAFETY: the debugger continues behind it.
    unsafe { asm!("int3") };
}

pub fn halt() -> ! {
    loop {
        // SAFETY: this CPU stops here for good.
        unsafe { asm!("cli", "hlt", options(nomem, nostack)) }
    }
}

/// Old CPUs count more slowly when they save power. Virtual machines rarely say that theirs do not.
pub fn is_counter_steady() -> bool {
    const IS_VIRTUAL: u32 = 1 << 31;
    const LAST_LEAF: u32 = 0x8000_0000;
    const POWER_LEAF: u32 = 0x8000_0007;
    const IS_STEADY: u32 = 1 << 8;
    let says_so = || __cpuid(LAST_LEAF).eax >= POWER_LEAF && __cpuid(POWER_LEAF).edx & IS_STEADY != 0;
    __cpuid(1).ecx & IS_VIRTUAL != 0 || says_so()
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
