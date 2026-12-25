use core::arch::asm;
use core::arch::x86_64::{__cpuid, __cpuid_count};
use core::fmt;

use crate::lock::NoInterrupts;

const NO_WRITES_TO_READ_ONLY_PAGES: u64 = 1 << 16;
const NO_PROGRAM_CODE_IN_RING_0: u64 = 1 << 20;
const HIDE_TABLES_FROM_PROGRAMS: u64 = 1 << 11;

pub struct Guards;

fn control_0() -> u64 {
    let value;
    // SAFETY: reading the register changes nothing.
    unsafe { asm!("mov {}, cr0", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value
}

/// # Safety
/// Nothing writes to a read-only page while `value` has the guard against it.
unsafe fn set_control_0(value: u64) {
    // SAFETY: passed on to the caller.
    unsafe { asm!("mov cr0, {}", in(reg) value, options(nostack, preserves_flags)) };
}

/// For the debugger, which puts breakpoints into the kernel's code.
pub fn write_anywhere<T>(write: impl FnOnce() -> T) -> T {
    let _turned_off = NoInterrupts::new();
    let before = control_0();
    // SAFETY: with fewer guards nothing faults that did not before, and the old value was in use.
    unsafe { set_control_0(before & !NO_WRITES_TO_READ_ONLY_PAGES) };
    let result = write();
    // SAFETY: as above.
    unsafe { set_control_0(before) };
    result
}

fn control() -> u64 {
    let value;
    // SAFETY: reading the register changes nothing.
    unsafe { asm!("mov {}, cr4", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value
}

pub fn turn_on_guards() {
    const LEAF: u32 = 7;
    // SAFETY: the kernel writes to a program's memory only after `user::prepare_write`.
    unsafe { set_control_0(control_0() | NO_WRITES_TO_READ_ONLY_PAGES) };
    if __cpuid(0).eax < LEAF {
        return;
    }
    let features = __cpuid_count(LEAF, 0);
    let known = [(features.ebx >> 7, NO_PROGRAM_CODE_IN_RING_0), (features.ecx >> 2, HIDE_TABLES_FROM_PROGRAMS)];
    let guards = known.into_iter().filter(|(feature, _)| feature & 1 != 0).fold(0, |all, (_, guard)| all | guard);
    // SAFETY: the CPU has these guards, and the kernel neither runs code of programs nor lets them read the tables.
    unsafe { asm!("mov cr4, {}", in(reg) control() | guards, options(nostack, preserves_flags)) };
}

impl fmt::Display for Guards {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        let control = control();
        let is_on = |guard| u8::from(control & guard != 0);
        let (code, tables) = (is_on(NO_PROGRAM_CODE_IN_RING_0), is_on(HIDE_TABLES_FROM_PROGRAMS));
        let writes = u8::from(control_0() & NO_WRITES_TO_READ_ONLY_PAGES != 0);
        write!(out, "WP={writes} SMEP={code} UMIP={tables} (CR4={control:x})")
    }
}
