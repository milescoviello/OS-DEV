use core::arch::asm;
use core::arch::x86_64::{__cpuid, __cpuid_count};
use core::fmt;

const NO_PROGRAM_CODE_IN_RING_0: u64 = 1 << 20;
const HIDE_TABLES_FROM_PROGRAMS: u64 = 1 << 11;

pub struct Guards;

fn control() -> u64 {
    let value;
    // SAFETY: reading the register changes nothing.
    unsafe { asm!("mov {}, cr4", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value
}

pub fn turn_on_guards() {
    const LEAF: u32 = 7;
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
        write!(out, "SMEP={code} UMIP={tables} (CR4={control:x})")
    }
}
