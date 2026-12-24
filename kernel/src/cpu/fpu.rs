use core::arch::asm;
use core::arch::x86_64::{__cpuid, __cpuid_count};
use core::cell::UnsafeCell;
use core::ffi::{c_int, c_void};

use capi::export;

const EMULATE: u64 = 1 << 2;
const MONITOR: u64 = 1 << 1;
const FXSR: u64 = 1 << 9;
const SIMD_EXCEPTIONS: u64 = 1 << 10;
const XSAVE: u64 = 1 << 18;

const HAS_XSAVE_AND_AVX: u32 = 1 << 26 | 1 << 28;
const X87_SSE_AVX: u32 = 0x7;
const AVX_512: u32 = 0xE0;
const STATE_LEAF: u32 = 0x0D;
const AVX_STATE: u32 = 2;
static ALL_EXCEPTIONS_MASKED: u32 = 0x1F80;

const LEGACY_SIZE: usize = 512;
const MOST_STATE: usize = 4096;

#[repr(C, align(64))]
struct Template<const SIZE: usize>(UnsafeCell<[u8; SIZE]>);

// SAFETY: a template is written once, before the first task that copies it.
unsafe impl<const SIZE: usize> Sync for Template<SIZE> {}

#[unsafe(no_mangle)]
static fpu_template: Template<LEGACY_SIZE> = Template(UnsafeCell::new([0; LEGACY_SIZE]));
#[unsafe(no_mangle)]
static fpu_xtemplate: Template<MOST_STATE> = Template(UnsafeCell::new([0; MOST_STATE]));

fn control_4() -> u64 {
    let value;
    // SAFETY: only reads the register.
    unsafe { asm!("mov {}, cr4", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value
}

/// # Safety
/// The CPU has what `bits` turn on.
unsafe fn turn_on_in_control_4(bits: u64) {
    // SAFETY: passed on to the caller.
    unsafe { asm!("mov cr4, {}", in(reg) control_4() | bits, options(nomem, nostack, preserves_flags)) };
}

fn reset() {
    // SAFETY: the floating-point unit is on, and this CPU has no floating-point state to keep.
    unsafe { asm!("fninit", "ldmxcsr [{}]", in(reg) &raw const ALL_EXCEPTIONS_MASKED, options(readonly, nostack)) };
}

fn turn_on() {
    // SAFETY: every x86-64 CPU has the floating-point unit and SSE.
    unsafe {
        let mut control_0: u64;
        asm!("mov {}, cr0", out(reg) control_0, options(nomem, nostack, preserves_flags));
        control_0 = control_0 & !EMULATE | MONITOR;
        asm!("mov cr0, {}", in(reg) control_0, options(nomem, nostack, preserves_flags));
        turn_on_in_control_4(FXSR | SIMD_EXCEPTIONS);
    }
    reset();
}

/// The CPU accepts the AVX-512 parts only all together, and only if it has every one of them.
fn wanted_state(supported: u32) -> u32 {
    let avx_512 = if supported & AVX_512 == AVX_512 { AVX_512 } else { 0 };
    supported & (X87_SSE_AVX | avx_512)
}

fn turn_on_xsave() -> bool {
    if __cpuid(1).ecx & HAS_XSAVE_AND_AVX != HAS_XSAVE_AND_AVX {
        return false;
    }
    // SAFETY: the CPU has XSAVE, and the state is one it accepts.
    unsafe {
        turn_on_in_control_4(XSAVE);
        let state = wanted_state(__cpuid_count(STATE_LEAF, 0).eax);
        asm!("xsetbv", in("ecx") 0, in("eax") state, in("edx") 0, options(nomem, nostack, preserves_flags));
    }
    true
}

pub fn enabled_state() -> u64 {
    if control_4() & XSAVE == 0 {
        return 0;
    }
    let (low, high): (u32, u32);
    // SAFETY: XSAVE is on, so the register exists.
    unsafe { asm!("xgetbv", in("ecx") 0, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags)) };
    u64::from(high) << 32 | u64::from(low)
}

pub fn state_size() -> usize {
    __cpuid_count(STATE_LEAF, 0).ebx as usize
}

pub fn avx_offset() -> usize {
    __cpuid_count(STATE_LEAF, AVX_STATE).ebx as usize
}

/// # Safety
/// `area` is 64-byte aligned and has room for `state_size` bytes, and XSAVE is on.
pub unsafe fn save(area: *mut c_void) {
    // SAFETY: passed on to the caller.
    unsafe { asm!("xsave [{}]", in(reg) area, in("eax") u32::MAX, in("edx") u32::MAX, options(nostack)) };
}

/// # Safety
/// `area` holds what `save` wrote.
pub unsafe fn restore(area: *const c_void) {
    // SAFETY: passed on to the caller.
    unsafe { asm!("xrstor [{}]", in(reg) area, in("eax") u32::MAX, in("edx") u32::MAX, options(nostack)) };
}

export! {
    fn fpu_init() {
        turn_on();
        // SAFETY: the template has the size and alignment the instruction needs.
        unsafe { asm!("fxsave [{}]", in(reg) fpu_template.0.get(), options(nostack)) };
    }
    fn fpu_init_ap() { turn_on() }
    fn fpu_enable_xsave() -> c_int { turn_on_xsave().into() }
    fn fpu_xcr0() -> u64 { enabled_state() }
    fn fpu_xsave_size() -> u32 { state_size() as u32 }
}

export! {
    unsafe fn fpu_save(area: *mut c_void) { asm!("fxsave [{}]", in(reg) area, options(nostack)) }
    unsafe fn fpu_restore(area: *const c_void) { asm!("fxrstor [{}]", in(reg) area, options(nostack)) }
    unsafe fn fpu_xsave_to(area: *mut c_void) { save(area) }
    unsafe fn fpu_xrstor_from(area: *const c_void) { restore(area) }
    unsafe fn fpu_xsave_template(area: *mut c_void) {
        reset();
        save(area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avx_512_is_taken_whole_or_not_at_all() {
        assert_eq!(wanted_state(0x2E7), 0xE7);
        assert_eq!(wanted_state(0x0A7), 0x07);
        assert_eq!(wanted_state(0x003), 0x03);
    }
}
