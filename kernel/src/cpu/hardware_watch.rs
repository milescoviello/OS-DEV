use core::sync::atomic::{AtomicU16, AtomicU64, Ordering::Relaxed};

use crate::pci::{self, Device};
use crate::port::Port;
use crate::shared::Shared;
use crate::{log, timer};

const INTEL: u32 = 0x8086;
/// Those whose timer is behind the power management ports: ICH9, and the 8 series with its variant for small laptops.
const CHIPSETS: [core::ops::RangeInclusive<u32>; 3] = [0x2912..=0x2919, 0x8C40..=0x8C5F, 0x9C40..=0x9C47];

const POWER_PORTS: u8 = 0x40;
const POWER_CONTROL: u8 = 0x44;
const POWER_IS_ON: u32 = 1 << 7;
const CHIPSET_REGISTERS: u8 = 0xF0;
const TIMER_FROM_POWER_PORTS: u16 = 0x60;

const RELOAD: u16 = 0x00;
const FIRST_STATUS: u16 = 0x04;
const SECOND_STATUS: u16 = 0x06;
const CONTROL: u16 = 0x08;
const START_VALUE: u16 = 0x12;

const IS_HALTED: u16 = 1 << 11;
const HAS_RUN_OUT: u16 = 1 << 3;
const RESTARTED_THE_MACHINE: u16 = 1 << 1;

/// The timer counts in steps of 0.6 s, and restarts the machine when it has run out twice.
const STEPS: u16 = 25;
const LONGEST_S: u16 = STEPS * 2 * 6 / 10;
const FEED_EVERY_MS: u64 = 3000;

static PORTS: AtomicU16 = AtomicU16::new(0);
static NEXT_FEED_MS: AtomicU64 = AtomicU64::new(0);

fn port(ports: u16, register: u16) -> Port<u16> {
    // SAFETY: these ports belong to the timer of the chipset, which only this module uses.
    unsafe { Port::new(ports + register) }
}

fn find() -> Option<Device> {
    let device = pci::at(0, 0x1F, 0);
    let ids = device.read(0);
    let is_known = ids & 0xFFFF == INTEL && CHIPSETS.iter().any(|known| known.contains(&(ids >> 16)));
    is_known.then_some(device)
}

/// Firmware can lock this bit, and then the timer never restarts anything.
fn may_restart(device: Device) -> bool {
    const IS_ON: u32 = 1;
    const CONTROL_AND_STATUS: u64 = 0x3410;
    const NEVER_RESTARTS: u32 = 1 << 5;
    let base = device.read(CHIPSET_REGISTERS);
    if base & IS_ON == 0 {
        return false;
    }
    let start = u64::from(base & !0x3FFF) + CONTROL_AND_STATUS;
    // SAFETY: the chipset says that its registers are there, and this one only holds switches.
    let register = unsafe { Shared::registers(start..start + 4) };
    register.write(0, register.read::<u32>(0) & !NEVER_RESTARTS);
    register.read::<u32>(0) & NEVER_RESTARTS == 0
}

fn start_timer(ports: u16) -> bool {
    let control = port(ports, CONTROL);
    let was_restart = port(ports, SECOND_STATUS).read() & RESTARTED_THE_MACHINE != 0;
    control.write(control.read() | IS_HALTED);
    port(ports, FIRST_STATUS).write(HAS_RUN_OUT);
    port(ports, SECOND_STATUS).write(RESTARTED_THE_MACHINE);
    port(ports, START_VALUE).write(STEPS);
    port(ports, RELOAD).write(1);
    control.write(control.read() & !IS_HALTED);
    if was_restart {
        log!("[watch] the machine stood still before, and the chipset restarted it");
    }
    control.read() & IS_HALTED == 0
}

/// For a machine that stands still so completely that no interrupt gets through any more.
pub fn start() {
    let Some(device) = find() else { return log!("[watch] no timer of a chipset that this kernel knows") };
    let ports = (device.read(POWER_PORTS) & 0xFF80) as u16;
    if ports == 0 || device.read(POWER_CONTROL) & POWER_IS_ON == 0 || !may_restart(device) {
        return log!("[watch] the firmware does not let the chipset's timer restart the machine");
    }
    if !start_timer(ports + TIMER_FROM_POWER_PORTS) {
        return log!("[watch] the chipset's timer does not start");
    }
    PORTS.store(ports + TIMER_FROM_POWER_PORTS, Relaxed);
    log!("[ ok ] hardware watch: a restart after {LONGEST_S} s without a sign of life");
}

pub fn feed() {
    let ports = PORTS.load(Relaxed);
    if ports == 0 || timer::ms() < NEXT_FEED_MS.load(Relaxed) {
        return;
    }
    NEXT_FEED_MS.store(timer::ms() + FEED_EVERY_MS, Relaxed);
    port(ports, FIRST_STATUS).write(HAS_RUN_OUT);
    port(ports, RELOAD).write(1);
}
