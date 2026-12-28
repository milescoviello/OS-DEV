use guests::controls::field::*;

use super::cpu::{Inner, LONG_MODE, LONG_MODE_ACTIVE, PAGING, control_0, set_long_mode};
use super::memory::Machine;
use super::session::{Session, exchanged_value};
use super::support::{CSTAR, FMASK, FS_BASE, GS_BASE, KERNEL_GS_BASE, LSTAR, STAR, SYSENTER, TSC_AUX};
use crate::cpu::time_stamp;

const PLATFORM: u32 = 0x17;
const TIME_STAMP: u32 = 0x10;
const APIC_BASE: u32 = 0x1B;
const FEATURE_CONTROL: u32 = 0x3A;
const MICROCODE: u32 = 0x8B;
const PLATFORM_INFORMATION: u32 = 0xCE;
const TYPE_CAPABILITY: u32 = 0xFE;
const FAST_STRINGS_AND_MORE: u32 = 0x1A0;
const ERROR_BANKS: u32 = 0x179;
const PAT: u32 = 0x277;
const EFER: u32 = 0xC000_0080;
/// Clocks that Linux shares with its guests. QEMU turns them off here even though no guest is offered them.
const SHARED_CLOCKS: [u32; 2] = [0x11, 0x12];

pub const LISTED: [u32; 14] = [
    SYSENTER[0],
    SYSENTER[1],
    SYSENTER[2],
    TIME_STAMP,
    PAT,
    FAST_STRINGS_AND_MORE,
    STAR,
    LSTAR,
    CSTAR,
    FMASK,
    KERNEL_GS_BASE,
    FS_BASE,
    GS_BASE,
    TSC_AUX,
];

const ERRORS_AT: usize = 33;
const ERROR_REGISTERS: usize = 128;
const KEPT: usize = ERRORS_AT + ERROR_REGISTERS;

/// Registers that only have to remember what was written: memory types, which the hardware ignores for a guest whose
/// memory is all ordinary, settings without an effect here, and what a CPU says about its own errors, which this kernel
/// never passes on.
pub struct Kept([u64; KEPT]);

fn place_of(number: u32) -> Option<usize> {
    Some(match number {
        0x200..=0x20F => number as usize - 0x200,
        0x268..=0x26F => 16 + number as usize - 0x268,
        0x250 => 24,
        0x258 => 25,
        0x259 => 26,
        0x2FF => 27,
        FAST_STRINGS_AND_MORE => 28,
        0x1D9 => 29,
        0x140 => 30,
        0x17A => 31,
        0x17B => 32,
        0x400..=0x47F => ERRORS_AT + number as usize - 0x400,
        _ => return None,
    })
}

impl Kept {
    pub const fn new() -> Self {
        let mut values = [0; KEPT];
        values[28] = 1;
        Self(values)
    }
}

fn is_whole_address(value: u64) -> bool {
    matches!(value.cast_signed() >> 47, 0 | -1)
}

pub fn get(inner: &Inner, session: &Session, number: u32) -> Option<u64> {
    const EIGHT_RANGES_AND_FIXED_ONES: u64 = 0x508;
    if let Some(value) = exchanged_value(&inner.exchanged, number) {
        // SAFETY: the place is in the page of this virtual CPU, and no guest runs with it now.
        return Some(unsafe { value.read() });
    }
    Some(match number {
        TIME_STAMP => time_stamp().wrapping_add(session.get(TSC_OFFSET)),
        APIC_BASE => inner.apic_base,
        MICROCODE => 1 << 32,
        TYPE_CAPABILITY => EIGHT_RANGES_AND_FIXED_ONES,
        PLATFORM | FEATURE_CONTROL | PLATFORM_INFORMATION | ERROR_BANKS => 0,
        _ if SHARED_CLOCKS.contains(&number) => 0,
        PAT => session.get(GUEST_PAT),
        EFER => session.get(GUEST_EFER),
        FS_BASE => session.get(GUEST_FS_BASE),
        GS_BASE => session.get(GUEST_GS_BASE),
        _ if number == SYSENTER[0] => session.get(GUEST_SYSENTER_CS),
        _ if number == SYSENTER[1] => session.get(GUEST_SYSENTER_ESP),
        _ if number == SYSENTER[2] => session.get(GUEST_SYSENTER_EIP),
        _ => inner.kept.0[place_of(number)?],
    })
}

fn set_features(session: &Session, value: u64) -> Option<()> {
    const SYSTEM_CALLS: u64 = 1 << 0;
    const NO_EXECUTE: u64 = 1 << 11;
    let is_paging = control_0(session) & PAGING != 0;
    let before = session.get(GUEST_EFER);
    let is_right = value & !(SYSTEM_CALLS | LONG_MODE | LONG_MODE_ACTIVE | NO_EXECUTE) == 0
        && !(is_paging && (value ^ before) & LONG_MODE != 0);
    is_right.then_some(())?;
    set_long_mode(session, value & !LONG_MODE_ACTIVE | before & LONG_MODE_ACTIVE);
    Some(())
}

pub fn set(inner: &mut Inner, session: &Session, machine: &Machine, number: u32, value: u64) -> Option<()> {
    let needs_whole_address = [LSTAR, CSTAR, KERNEL_GS_BASE, FS_BASE, GS_BASE, SYSENTER[1], SYSENTER[2]];
    if needs_whole_address.contains(&number) && !is_whole_address(value) {
        return None;
    }
    if let Some(place) = exchanged_value(&inner.exchanged, number) {
        // SAFETY: as in `get`.
        unsafe { place.write(value) };
        return Some(());
    }
    match number {
        TIME_STAMP => session.set(TSC_OFFSET, machine.offset_for_counter(value)),
        APIC_BASE => inner.apic_base = value,
        MICROCODE => {}
        _ if SHARED_CLOCKS.contains(&number) => (value == 0).then_some(())?,
        PAT => {
            value.to_le_bytes().iter().all(|kind| matches!(kind, 0 | 1 | 4..=7)).then_some(())?;
            session.set(GUEST_PAT, value);
        }
        EFER => {
            set_features(session, value)?;
            inner.forgets_addresses = true;
        }
        FS_BASE => session.set(GUEST_FS_BASE, value),
        GS_BASE => session.set(GUEST_GS_BASE, value),
        _ if number == SYSENTER[0] => session.set(GUEST_SYSENTER_CS, value),
        _ if number == SYSENTER[1] => session.set(GUEST_SYSENTER_ESP, value),
        _ if number == SYSENTER[2] => session.set(GUEST_SYSENTER_EIP, value),
        _ => inner.kept.0[place_of(number)?] = value,
    }
    Some(())
}
