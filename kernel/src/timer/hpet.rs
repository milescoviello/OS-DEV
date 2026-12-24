use core::ffi::c_int;

use capi::export;

use crate::bindings::acpi_hpet_base;
use crate::log;
use crate::memory::map_device;
use crate::once::Once;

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
    registers: *mut u64,
    period_fs: u64,
}

// SAFETY: the registers stay mapped on every CPU, and each access is one read or write.
unsafe impl Send for Hpet {}
// SAFETY: as above.
unsafe impl Sync for Hpet {}

static HPET: Once<Option<Hpet>> = Once::new();

impl Hpet {
    fn read(&self, offset: usize) -> u64 {
        // SAFETY: `registers` maps the device's `SIZE` bytes.
        unsafe { self.registers.byte_add(offset).read_volatile() }
    }

    fn write(&self, offset: usize, value: u64) {
        // SAFETY: as in `read`.
        unsafe { self.registers.byte_add(offset).write_volatile(value) }
    }

    fn find() -> Option<Self> {
        // SAFETY: only reads the firmware's tables.
        let start = unsafe { acpi_hpet_base() };
        if start == 0 {
            log!("[hpet] no HPET table (high-res clock unavailable; PIT tick still used).");
            return None;
        }
        // SAFETY: the firmware's table says the timer's registers are at this address.
        let mut hpet = Self { registers: unsafe { map_device(start..start + SIZE) }, period_fs: 0 };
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
}

fn hpet() -> Option<&'static Hpet> {
    HPET.get(Hpet::find).as_ref()
}

export! {
    fn hpet_init() { hpet(); }
    fn hpet_present() -> c_int { hpet().is_some().into() }
    fn hpet_hz() -> u64 { hpet().map_or(0, Hpet::hz) }
    fn hpet_counter() -> u64 { hpet().map_or(0, |hpet| hpet.read(COUNTER)) }
    fn hpet_ns() -> u64 {
        hpet().map_or(0, |hpet| hpet.read(COUNTER).wrapping_mul(hpet.period_fs) / FS_PER_NS)
    }
}
