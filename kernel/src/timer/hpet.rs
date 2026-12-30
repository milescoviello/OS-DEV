use core::ffi::c_int;

use crate::cpu::time_stamp;
use crate::once::Once;
use crate::shared::Shared;
use crate::{acpi, log};

const SIZE: u64 = 0x400;
const CAPABILITIES: usize = 0x000;
const CONFIGURATION: usize = 0x010;
const COUNTER: usize = 0x0F0;
const IS_64_BIT: u64 = 1 << 13;
const RUN: u64 = 1;
const LONGEST_PERIOD_FS: u64 = 100_000_000;
const FS_PER_SECOND: u64 = 1_000_000_000_000_000;
const FS_PER_NS: u64 = 1_000_000;

struct Hpet {
    registers: Shared,
    period_fs: u64,
}

static HPET: Once<Option<Hpet>> = Once::new();

impl Hpet {
    fn read(&self, offset: usize) -> u64 {
        self.registers.read(offset)
    }

    fn write(&self, offset: usize, value: u64) {
        self.registers.write(offset, value);
    }

    fn find() -> Option<Self> {
        let Some(start) = acpi::hpet() else {
            log!("[hpet] no HPET table (high-res clock unavailable; PIT tick still used).");
            return None;
        };
        // SAFETY: the firmware's table says the timer's registers are at this address.
        let mut hpet = Self { registers: unsafe { Shared::registers(start..start + SIZE) }, period_fs: 0 };
        let capabilities = hpet.read(CAPABILITIES);
        hpet.period_fs = capabilities >> 32;
        if hpet.period_fs == 0 || hpet.period_fs > LONGEST_PERIOD_FS {
            log!("[hpet] bad counter period {} fs — disabling.", hpet.period_fs);
            return None;
        }
        hpet.write(CONFIGURATION, hpet.read(CONFIGURATION) | RUN);
        log!(
            "[ ok ] HPET: {}-bit counter @ {} Hz (period {} fs), main counter enabled",
            if capabilities & IS_64_BIT != 0 { 64 } else { 32 },
            hpet.hz(),
            hpet.period_fs
        );
        Some(hpet)
    }

    fn hz(&self) -> u64 {
        FS_PER_SECOND / self.period_fs
    }

    fn mask(&self) -> u64 {
        if self.read(CAPABILITIES) & IS_64_BIT != 0 { u64::MAX } else { u32::MAX.into() }
    }
}

fn hpet() -> Option<&'static Hpet> {
    HPET.get(Hpet::find).as_ref()
}

pub struct Look {
    pub cycles: u64,
    pub width: u64,
    count: u64,
    period_fs: u64,
    mask: u64,
}

impl Look {
    pub fn now() -> Option<Self> {
        let hpet = HPET.done()?.as_ref()?;
        let before = time_stamp();
        let count = hpet.read(COUNTER);
        let width = time_stamp().saturating_sub(before);
        Some(Self { cycles: before + width / 2, width, count, period_fs: hpet.period_fs, mask: hpet.mask() })
    }

    pub fn ns_since(&self, first: &Self) -> u64 {
        let count = self.count.wrapping_sub(first.count) & self.mask;
        (u128::from(count) * u128::from(self.period_fs) / u128::from(FS_PER_NS)) as u64
    }

    #[cfg(test)]
    pub fn made_up(ns: u64, cycles: u64, width: u64) -> Self {
        Self { cycles, width, count: ns, period_fs: FS_PER_NS, mask: u64::MAX }
    }
}

pub fn longest_ns() -> u64 {
    const LONGEST_USEFUL: u64 = 400_000_000_000;
    let of_counter = |hpet: &Hpet| u128::from(hpet.mask()) * u128::from(hpet.period_fs) / u128::from(FS_PER_NS);
    let longest = HPET.done().and_then(Option::as_ref).map_or(0, of_counter);
    longest.min(LONGEST_USEFUL.into()) as u64
}

pub struct Alarm {
    hpet: &'static Hpet,
    registers: usize,
}

impl Alarm {
    /// The first two timers can stand in for older ones of the PC.
    const INDEX: u64 = 2;
    const SETTINGS: usize = 0x00;
    const TIME: usize = 0x08;

    pub fn find() -> Option<Self> {
        const FIRST: usize = 0x100;
        const SIZE_EACH: usize = 0x20;
        let hpet = hpet()?;
        let last = hpet.read(CAPABILITIES) >> 8 & 0x1F;
        (last >= Self::INDEX).then_some(Self { hpet, registers: FIRST + Self::INDEX as usize * SIZE_EACH })
    }

    pub fn reachable_inputs(&self) -> u32 {
        (self.hpet.read(self.registers + Self::SETTINGS) >> 32) as u32
    }

    pub fn start(&self, input: u32) {
        const IS_ON: u64 = 1 << 2;
        const KEPT: u64 = !(1 << 1 | 1 << 2 | 1 << 3 | 1 << 8 | 0x1F << 9 | 1 << 14);
        let settings = self.registers + Self::SETTINGS;
        self.hpet.write(settings, self.hpet.read(settings) & KEPT | IS_ON | u64::from(input) << 9);
    }

    pub fn set(&self, ms: u64) {
        let cycles = self.hpet.hz() / 1000 * ms;
        self.hpet.write(self.registers + Self::TIME, self.hpet.read(COUNTER).wrapping_add(cycles));
    }
}

pub fn hpet_present() -> c_int {
    hpet().is_some().into()
}

pub fn hpet_hz() -> u64 {
    hpet().map_or(0, Hpet::hz)
}

pub fn hpet_counter() -> u64 {
    hpet().map_or(0, |hpet| hpet.read(COUNTER))
}

pub fn hpet_ns() -> u64 {
    hpet().map_or(0, |hpet| hpet.read(COUNTER).wrapping_mul(hpet.period_fs) / FS_PER_NS)
}

pub fn start() {
    hpet();
}
