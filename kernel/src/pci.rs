pub mod files;

use core::ffi::c_int;
use core::fmt::{self, Write};
use core::hint::spin_loop;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU32, Ordering::*};

use capi::export;

use crate::bindings::{pci_device_t, task_create_stack, task_exit, task_yield};
use crate::lock::Lock;
use crate::log;
use crate::once::Once;
use crate::port::Port;

const ENABLE: u32 = 1 << 31;
const NO_DEVICE: u16 = 0xFFFF;
const MAX_FOUND: usize = 256;
const SLOTS: u8 = 32;
const FUNCTIONS: u8 = 8;

const IDS: u8 = 0x00;
const COMMAND: u8 = 0x04;
const STATUS: u8 = 0x06;
const CLASS: u8 = 0x08;
const HEADER: u8 = 0x0C;
const BARS: u8 = 0x10;
const CAPABILITIES: u8 = 0x34;
const INTERRUPT_LINE: u8 = 0x3C;

const PORTS: u32 = 1 << 0;
const MEMORY_AND_BUS_MASTER: u32 = 1 << 1 | 1 << 2;
const HAS_CAPABILITIES: u16 = 1 << 4;
const MANY_FUNCTIONS: u32 = 1 << 23;
const MAX_CAPABILITIES: usize = 48;

const ABSENT: pci_device_t = pci_device_t {
    bus: 0,
    slot: 0,
    func: 0,
    vendor_id: 0,
    device_id: 0,
    class_id: 0,
    subclass: 0,
    prog_if: 0,
    valid: 0,
};

struct Config {
    address: Port<u32>,
    data: Port<u32>,
}

impl Config {
    fn select(&self, device: Device, register: u8) {
        self.address.write(ENABLE | device.0 << 8 | u32::from(register & !3));
    }

    fn read(&self, device: Device, register: u8) -> u32 {
        self.select(device, register);
        for _ in 0..SELECT_DELAY.load(Relaxed) {
            spin_loop();
        }
        self.data.read()
    }

    fn write(&self, device: Device, register: u8, value: u32) {
        self.select(device, register);
        self.data.write(value);
    }
}

// SAFETY: the PC's PCI configuration ports, which only this module uses.
static CONFIG: Lock<Config> = Lock::new(unsafe { Config { address: Port::new(0xCF8), data: Port::new(0xCFC) } });

#[derive(Clone, Copy)]
pub struct Device(u32);

impl Device {
    fn new(bus: u8, slot: u8, function: u8) -> Self {
        Self(u32::from(bus) << 8 | u32::from(slot % SLOTS) << 3 | u32::from(function % FUNCTIONS))
    }

    pub fn read(self, register: u8) -> u32 {
        CONFIG.lock().read(self, register)
    }

    fn write(self, register: u8, value: u32) {
        CONFIG.lock().write(self, register, value);
    }

    fn read_part(self, register: u8) -> u32 {
        self.read(register) >> (u32::from(register & 3) * 8)
    }

    fn write_part(self, register: u8, value: u32, mask: u32) {
        let shift = u32::from(register & 3) * 8;
        let config = CONFIG.lock();
        let rest = config.read(self, register) & !(mask << shift);
        config.write(self, register, rest | value << shift);
    }

    pub fn read_u16(self, register: u8) -> u16 {
        self.read_part(register) as u16
    }

    pub fn write_u16(self, register: u8, value: u16) {
        self.write_part(register, value.into(), 0xFFFF);
    }

    fn bar(self, index: u8) -> u32 {
        let value = self.read(BARS + index * 4);
        value & if value & 1 != 0 { !0x3 } else { !0xF }
    }

    pub fn memory(self, bar: u8) -> Option<u64> {
        Some(u64::from(self.bar(bar))).filter(|&address| address != 0)
    }

    pub fn interrupt_line(self) -> u8 {
        self.read(INTERRUPT_LINE) as u8
    }

    pub fn memory_64(self, bar: u8) -> Option<u64> {
        const IS_64_BIT: u32 = 2 << 1;
        const KIND: u32 = 3 << 1;
        let is_long = self.read(BARS + bar * 4) & KIND == IS_64_BIT;
        let high = if is_long { self.read(BARS + (bar + 1) * 4) } else { 0 };
        Some(u64::from(high) << 32 | u64::from(self.bar(bar))).filter(|&address| address != 0)
    }

    pub fn ports(self, bar: u8) -> u16 {
        self.bar(bar) as u16
    }

    fn enable(self, features: u32) {
        self.write(COMMAND, self.read(COMMAND) | features);
    }

    pub fn enable_memory(self) {
        self.enable(MEMORY_AND_BUS_MASTER);
    }

    pub fn enable_ports_and_memory(self) {
        self.enable(PORTS | MEMORY_AND_BUS_MASTER);
    }

    pub fn capability(self, wanted: u8) -> Option<u8> {
        if self.read_part(STATUS) as u16 & HAS_CAPABILITIES == 0 {
            return None;
        }
        let mut at = self.read(CAPABILITIES) as u8 & !3;
        for _ in 0..MAX_CAPABILITIES {
            if at == 0 {
                break;
            }
            let [kind, next, ..] = self.read(at).to_le_bytes();
            if kind == wanted {
                return Some(at);
            }
            at = next & !3;
        }
        None
    }
}

struct Found {
    devices: [pci_device_t; MAX_FOUND],
    count: usize,
}

impl Found {
    fn scan() -> Self {
        let mut found = Self { devices: [ABSENT; MAX_FOUND], count: 0 };
        for bus in 0..=u8::MAX {
            for slot in 0..SLOTS {
                if !found.add(bus, slot, 0) || Device::new(bus, slot, 0).read(HEADER) & MANY_FUNCTIONS == 0 {
                    continue;
                }
                for function in 1..FUNCTIONS {
                    found.add(bus, slot, function);
                }
            }
        }
        found
    }

    fn add(&mut self, bus: u8, slot: u8, function: u8) -> bool {
        let device = Device::new(bus, slot, function);
        let ids = device.read(IDS);
        if ids as u16 == NO_DEVICE {
            return false;
        }
        let [_, prog_if, subclass, class_id] = device.read(CLASS).to_le_bytes();
        if let Some(entry) = self.devices.get_mut(self.count) {
            *entry = pci_device_t {
                bus,
                slot,
                func: function,
                vendor_id: ids as u16,
                device_id: (ids >> 16) as u16,
                class_id,
                subclass,
                prog_if,
                valid: 1,
            };
            self.count += 1;
        }
        true
    }
}

fn found() -> &'static [pci_device_t] {
    static FOUND: Once<Found> = Once::new();
    let found = FOUND.get(Found::scan);
    &found.devices[..found.count]
}

pub fn find_class(class: [u8; 3]) -> Option<Device> {
    found().iter().find(|found| [found.class_id, found.subclass, found.prog_if] == class).map(of)
}

fn first(wanted: impl Fn(&pci_device_t) -> bool) -> pci_device_t {
    found().iter().copied().find(|device| wanted(device)).unwrap_or(ABSENT)
}

pub fn find(vendor: u16, id: u16) -> Option<Device> {
    found().iter().find(|found| (found.vendor_id, found.device_id) == (vendor, id)).map(of)
}

pub fn of(device: &pci_device_t) -> Device {
    Device::new(device.bus, device.slot, device.func)
}

static SELECT_DELAY: AtomicU32 = AtomicU32::new(0);
static TEST: Test = Test {
    expected: AtomicU32::new(0),
    reads: AtomicU32::new(0),
    wrong: AtomicU32::new(0),
    readers: AtomicU32::new(0),
};

struct Test {
    expected: AtomicU32,
    reads: AtomicU32,
    wrong: AtomicU32,
    readers: AtomicU32,
}

impl Test {
    const READS: u32 = 40;
    const LONGEST_WAIT: u32 = 100_000;

    fn read(&self, device: Device, expected: u32) {
        for _ in 0..Self::READS {
            self.wrong.fetch_add(u32::from(device.read(IDS) != expected), Relaxed);
            self.reads.fetch_add(1, Relaxed);
            // SAFETY: called from a task that holds no lock.
            unsafe { task_yield() };
        }
        self.readers.fetch_sub(1, Release);
    }
}

unsafe extern "C" fn second_reader() {
    if let Some(device) = found().get(1) {
        TEST.read(of(device), TEST.expected.load(Relaxed));
    }
    // SAFETY: this is a task of its own, with nothing left to release.
    unsafe { task_exit() };
}

/// Two CPUs read different devices while the gap between choosing a register and reading it is held open, so a missing
/// lock hands one of them the other's answer.
fn self_test() {
    let [first, second, ..] = found() else {
        return log!("[ ok ] pci: config-space concurrency test skipped (<2 devices)");
    };
    let first = of(first);
    TEST.expected.store(of(second).read(IDS), Relaxed);
    let expected = first.read(IDS);
    SELECT_DELAY.store(2000, Relaxed);
    TEST.readers.store(2, Relaxed);
    // SAFETY: the task runs a function that only reads statics, on a stack of its own.
    if unsafe { task_create_stack(Some(second_reader), 0, null_mut(), 16 * 1024) }.is_null() {
        TEST.readers.fetch_sub(1, Relaxed);
    }
    TEST.read(first, expected);
    for _ in 0..Test::LONGEST_WAIT {
        if TEST.readers.load(Acquire) == 0 {
            break;
        }
        // SAFETY: called from the boot task, which holds no lock.
        unsafe { task_yield() };
    }
    SELECT_DELAY.store(0, Relaxed);
    let (wrong, reads) = (TEST.wrong.load(Relaxed), TEST.reads.load(Relaxed));
    if wrong == 0 {
        log!(
            "[ ok ] pci: {reads} concurrent config reads of 2 devices with the address->data window forced open, 0 crossed"
        );
    } else {
        log!("[FAIL] pci: {wrong} of {reads} concurrent config reads returned another device's register");
    }
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    found().iter().try_for_each(|device| {
        let place = (device.bus, device.slot, device.func);
        write!(out, "    {:02x}:{:02x}.{:x}  ", place.0, place.1, place.2)?;
        let kind = (device.class_id, device.subclass);
        writeln!(out, "{:04x}:{:04x}  class {:02x}:{:02x}", device.vendor_id, device.device_id, kind.0, kind.1)
    })
}

export! {
    fn pci_read32(bus: u8, slot: u8, func: u8, off: u8) -> u32 { Device::new(bus, slot, func).read(off) }
    fn pci_read16(bus: u8, slot: u8, func: u8, off: u8) -> u16 { Device::new(bus, slot, func).read_part(off & !1) as u16 }
    fn pci_read8(bus: u8, slot: u8, func: u8, off: u8) -> u8 { Device::new(bus, slot, func).read_part(off) as u8 }
    fn pci_write32(bus: u8, slot: u8, func: u8, off: u8, v: u32) { Device::new(bus, slot, func).write(off, v) }
    fn pci_write16(bus: u8, slot: u8, func: u8, off: u8, v: u16) {
        Device::new(bus, slot, func).write_part(off & !1, u32::from(v), 0xFFFF)
    }
    fn pci_write8(bus: u8, slot: u8, func: u8, off: u8, v: u8) {
        Device::new(bus, slot, func).write_part(off, u32::from(v), 0xFF)
    }
    fn pci_find(vendor: u16, device: u16) -> pci_device_t {
        first(|found| found.vendor_id == vendor && found.device_id == device)
    }
    fn pci_find_class(class_id: u8, subclass: u8, prog_if: u8) -> pci_device_t {
        first(|found| [found.class_id, found.subclass, found.prog_if] == [class_id, subclass, prog_if])
    }
    fn pci_enumerate() { crate::console::print(format_args!("{}", fmt::from_fn(|out| print(out)))) }
    fn pci_selftest() { self_test() }
}

export! {
    unsafe fn pci_find_cap(d: *const pci_device_t, cap_id: u8) -> u8 { of(&*d).capability(cap_id).unwrap_or(0) }
    unsafe fn pci_bar(d: *const pci_device_t, bar: c_int) -> u32 { of(&*d).bar(bar as u8) }
    unsafe fn pci_enable_bus_master(d: *const pci_device_t) { of(&*d).enable(MEMORY_AND_BUS_MASTER) }
    unsafe fn pci_collect(out: *mut pci_device_t, max: c_int) -> c_int {
        if !out.is_null() {
            for (i, device) in found().iter().take(max.max(0) as usize).enumerate() {
                out.add(i).write(*device);
            }
        }
        found().len() as c_int
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_address_holds_bus_slot_and_function() {
        assert_eq!(Device::new(1, 2, 3).0 << 8, 1 << 16 | 2 << 11 | 3 << 8);
        assert_eq!(Device::new(255, 31, 7).0, 0xFFFF);
    }
}
