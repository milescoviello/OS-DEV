use alloc::vec::Vec;
use core::arch::x86_64::__cpuid_count;
use core::sync::atomic::{AtomicU8, Ordering::Relaxed};

use guests::controls::{choose, entry, exit, pin, primary, secondary};
use guests::features::{self, Allowed, Entry};

use crate::cpu::{fpu, read_register};
use crate::log;
use crate::memory::frames::Frame;
use crate::memory::window;
use crate::once::Once;

const FEATURE_CONTROL: u32 = 0x3A;
const IS_LOCKED: u64 = 1 << 0;
const ALLOWS_GUESTS: u64 = 1 << 2;

pub const KERNEL_GS_BASE: u32 = 0xC000_0102;
pub const TSC_AUX: u32 = 0xC000_0103;
pub const FS_BASE: u32 = 0xC000_0100;
pub const GS_BASE: u32 = 0xC000_0101;
pub const STAR: u32 = 0xC000_0081;
pub const LSTAR: u32 = 0xC000_0082;
pub const CSTAR: u32 = 0xC000_0083;
pub const FMASK: u32 = 0xC000_0084;
pub const SYSENTER: [u32; 3] = [0x174, 0x175, 0x176];
/// The hardware leaves these to the kernel, which has it exchange them at every entry and exit.
pub const EXCHANGED: [u32; 6] = [STAR, LSTAR, CSTAR, FMASK, KERNEL_GS_BASE, TSC_AUX];

pub struct Support {
    pub revision: u32,
    pub pin: u32,
    pub primary: u32,
    pub secondary: u32,
    pub exit: u32,
    pub entry: u32,
    pub marks_dirty: bool,
    pub cr4_possible: u64,
    pub register_map: u64,
    pub timer_shift: Option<u32>,
    pub features: Vec<Entry>,
    pub state: u64,
}

fn capability(number: u32) -> u64 {
    // SAFETY: the callers know that the CPU has VMX, and with it these registers.
    unsafe { read_register(number) }
}

pub fn has_vmx() -> bool {
    const VMX: u32 = 1 << 5;
    __cpuid_count(1, 0).ecx & VMX != 0
}

/// Firmware can lock the unit off. Without firmware's word, each CPU has to be told that guests are allowed.
pub fn allow_on_this_cpu() -> bool {
    let value = capability(FEATURE_CONTROL);
    if value & IS_LOCKED == 0 {
        // SAFETY: the register is not locked, and these bits only turn the unit on.
        unsafe { crate::cpu::write_register(FEATURE_CONTROL, value | IS_LOCKED | ALLOWS_GUESTS) };
        return true;
    }
    value & ALLOWS_GUESTS != 0
}

/// One bit for each register: half of the page for reads, half for writes, and each half for low and high numbers.
fn fill_register_map(page: &Frame, has_tsc_aux: bool) {
    let map = window::<AtomicU8>(page.address());
    // SAFETY: the page is a whole one, and nobody else knows it yet.
    let bytes = |at: usize| unsafe { &*map.add(at) };
    (0..4096).for_each(|at| bytes(at).store(0xFF, Relaxed));
    let own = EXCHANGED.into_iter().filter(|&number| number != TSC_AUX || has_tsc_aux);
    for number in own.chain(SYSENTER).chain([FS_BASE, GS_BASE]) {
        let (part, index) = if number >= 0xC000_0000 { (1024, number - 0xC000_0000) } else { (0, number) };
        for half in [0, 2048] {
            bytes(half + part + index as usize / 8).fetch_and(!(1 << (index % 8)), Relaxed);
        }
    }
}

impl Support {
    fn find() -> Result<Self, &'static str> {
        const BASIC: u32 = 0x480;
        const CR4_POSSIBLE: u32 = 0x489;
        const SECONDARY: u32 = 0x48B;
        const EPT_AND_VPID: u32 = 0x48C;
        const PIN: u32 = 0x48D;
        const PRIMARY: u32 = 0x48E;
        const EXIT: u32 = 0x48F;
        const ENTRY: u32 = 0x490;
        const MISCELLANEOUS: u32 = 0x485;
        const HAS_EXACT_CONTROLS: u64 = 1 << 55;
        const FOUR_LEVELS_CACHED: u64 = 1 << 6 | 1 << 14;
        const MARKS_DIRTY: u64 = 1 << 21;
        const FORGETS_ONE: u64 = 1 << 20 | 1 << 25 | 1 << 32 | 1 << 41;
        const VMXE: u64 = 1 << 13;
        const SMXE: u64 = 1 << 14;
        const FIVE_LEVELS: u64 = 1 << 12;
        const XSAVE: u64 = 1 << 18;
        const MISSING_CONTROL: &str = "its unit for them lacks a control";
        const NO_MEMORY: &str = "there is no memory";

        let needs = |is_there: bool, what| is_there.then_some(()).ok_or(what);
        needs(has_vmx(), "it has no unit for them")?;
        needs(allow_on_this_cpu(), "the firmware has turned that off")?;
        let basic = capability(BASIC);
        needs(basic & HAS_EXACT_CONTROLS != 0, "it needs an exit for every change of CR3")?;
        let pages = capability(EPT_AND_VPID);
        let needed_pages = FOUR_LEVELS_CACHED | FORGETS_ONE;
        needs(pages & needed_pages == needed_pages, "its second set of page tables is too old")?;
        let needed = pin::EXTERNAL_INTERRUPTS | pin::NMIS | pin::VIRTUAL_NMIS;
        let pin = choose(capability(PIN), needed, pin::TIMER).ok_or(MISSING_CONTROL)?;
        let needed = primary::TSC_OFFSET
            | primary::HLT
            | primary::MWAIT
            | primary::RDPMC
            | primary::CR8_LOADS
            | primary::CR8_STORES
            | primary::DEBUG_REGISTERS
            | primary::ALL_IO
            | primary::MSR_BITMAP
            | primary::MONITOR
            | primary::SECONDARY;
        let primary = choose(capability(PRIMARY), needed, 0).ok_or(MISSING_CONTROL)?;
        needs(primary & (primary::CR3_LOADS | primary::CR3_STORES) == 0, MISSING_CONTROL)?;
        let needed = secondary::EPT | secondary::VPID | secondary::WBINVD | secondary::UNRESTRICTED;
        let secondary = choose(capability(SECONDARY), needed, secondary::RDTSCP | secondary::INVPCID)
            .ok_or("it cannot start a guest without paging")?;
        let has_tsc_aux = secondary & secondary::RDTSCP != 0;
        let state = fpu::enabled_state();
        let allowed = Allowed { state, invpcid: secondary & secondary::INVPCID != 0, rdtscp: has_tsc_aux };
        let ask = |leaf, index| {
            let found = __cpuid_count(leaf, index);
            [found.eax, found.ebx, found.ecx, found.edx]
        };
        let page = Frame::new().ok_or(NO_MEMORY)?;
        fill_register_map(&page, has_tsc_aux);
        let exits = exit::SAVE_DEBUG
            | exit::HOST_IS_64_BIT
            | exit::SAVE_PAT
            | exit::LOAD_PAT
            | exit::SAVE_EFER
            | exit::LOAD_EFER;
        Ok(Self {
            revision: basic as u32 & 0x7FFF_FFFF,
            timer_shift: (pin & pin::TIMER != 0).then_some(capability(MISCELLANEOUS) as u32 & 0x1F),
            pin,
            primary,
            secondary,
            exit: choose(capability(EXIT), exits, 0).ok_or(MISSING_CONTROL)?,
            entry: choose(capability(ENTRY), entry::LOAD_DEBUG | entry::LOAD_PAT | entry::LOAD_EFER, 0)
                .ok_or(MISSING_CONTROL)?,
            marks_dirty: pages & MARKS_DIRTY != 0,
            cr4_possible: capability(CR4_POSSIBLE) & !(VMXE | SMXE | FIVE_LEVELS | if state == 0 { XSAVE } else { 0 }),
            features: features::supported(ask, allowed).ok_or(NO_MEMORY)?,
            state,
            register_map: page.into_address(),
        })
    }

    /// Without XSAVE there are only the oldest two parts, and nothing chooses between them.
    pub fn parts_of_state(&self) -> u64 {
        const X87_AND_SSE: u64 = 3;
        if self.state == 0 { X87_AND_SSE } else { self.state }
    }

    pub fn has_tsc_aux(&self) -> bool {
        self.secondary & secondary::RDTSCP != 0
    }
}

pub fn support() -> Option<&'static Support> {
    static SUPPORT: Once<Option<Support>> = Once::new();
    let make = || {
        let found = Support::find();
        match &found {
            Ok(_) => log!("[guests] this CPU can run virtual machines"),
            Err(why) => log!("[guests] no virtual machines on this CPU: {why}"),
        }
        found.ok()
    };
    SUPPORT.get(make).as_ref()
}
