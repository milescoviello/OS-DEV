pub mod files;

use core::fmt::{self, Write};
use core::hint::spin_loop;
use core::sync::atomic::{AtomicU32, Ordering::*};

use crate::lock::Lock;
use crate::log;
use crate::once::Once;
use crate::port::Port;
use crate::task::{self, new::Plan};

#[derive(Clone, Copy, Debug)]
pub struct Found {
    pub bus: u8,
    pub slot: u8,
    pub func: u8,
    pub vendor_id: u16,
    pub device_id: u16,
    pub class_id: u8,
    pub subclass: u8,
    pub prog_if: u8,
    /// As powers of two, because the list of all devices is made on a stack.
    pub memory_size_bits: [u8; BAR_COUNT],
}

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
const BAR_COUNT: usize = 6;
const CAPABILITIES: u8 = 0x34;
const INTERRUPT_LINE: u8 = 0x3C;

const PORTS: u32 = 1 << 0;
const MEMORY: u32 = 1 << 1;
const BUS_MASTER: u32 = 1 << 2;
const HAS_CAPABILITIES: u16 = 1 << 4;
const MANY_FUNCTIONS: u32 = 1 << 23;
const MAX_CAPABILITIES: usize = 48;

const ABSENT: Found = Found {
    bus: 0,
    slot: 0,
    func: 0,
    vendor_id: 0,
    device_id: 0,
    class_id: 0,
    subclass: 0,
    prog_if: 0,
    memory_size_bits: [0; BAR_COUNT],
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

    pub fn place(self) -> (u32, u32, u32) {
        (self.0 >> 8, self.0 >> 3 & 0x1F, self.0 & 7)
    }

    pub fn read(self, register: u8) -> u32 {
        CONFIG.lock().read(self, register)
    }

    pub fn write(self, register: u8, value: u32) {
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

    /// A device answers with the bits that it does not decode as zeros.
    pub fn memory_size(self, bar: u8) -> Option<u64> {
        let register = BARS + bar * 4;
        let before = self.read(register);
        if before & 1 != 0 {
            return None;
        }
        self.write(register, u32::MAX);
        let answer = self.read(register) & !0xF;
        self.write(register, before);
        (answer != 0).then_some(u64::from(!answer) + 1)
    }

    /// Asking for the size moves the registers for a moment, so this is only done before a driver uses them.
    fn memory_size_bits(self) -> [u8; BAR_COUNT] {
        const KIND: u32 = 0x7F_0000;
        const IS_64_BIT: u32 = 2 << 1;
        let mut sizes = [0; BAR_COUNT];
        if self.read(HEADER) & KIND != 0 {
            return sizes;
        }
        let before = self.read(COMMAND) & 0xFFFF;
        self.write(COMMAND, before & !(PORTS | MEMORY));
        let mut bar = 0;
        while bar < BAR_COUNT as u8 {
            sizes[usize::from(bar)] = self.memory_size(bar).map_or(0, |size| size.ilog2() as u8);
            let is_long = self.read(BARS + bar * 4) & 7 == IS_64_BIT;
            bar += if is_long { 2 } else { 1 };
        }
        self.write(COMMAND, before);
        sizes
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

    /// The device can still have addresses from the firmware or from the kernel before this one, and would write there.
    /// The driver stops it first and then calls `let_it_use_memory`.
    fn enable(self, features: u32) {
        self.write(COMMAND, self.read(COMMAND) & !BUS_MASTER | features);
    }

    pub fn keep_from_memory(self) {
        self.enable(0);
    }

    pub fn let_it_use_memory(self) {
        self.write(COMMAND, self.read(COMMAND) | BUS_MASTER);
    }

    pub fn enable_registers(self) {
        self.enable(MEMORY);
    }

    pub fn enable_ports_and_registers(self) {
        self.enable(PORTS | MEMORY);
    }

    pub fn capability(self, wanted: u8) -> Option<u8> {
        self.capabilities(wanted).next()
    }

    /// A device in the state D3 has no power for most of itself, and forgets what the firmware and the kernel set up.
    pub fn switch_off_and_on(self) {
        const POWER_MANAGEMENT: u8 = 0x01;
        const MESSAGES: u8 = 0x05;
        const POWER_CONTROL: u8 = 4;
        const OFF: u32 = 3;
        const WAS_WOKEN: u32 = 1 << 15;
        const WAIT_MS: u64 = 20;
        let Some(power) = self.capability(POWER_MANAGEMENT).map(|at| at + POWER_CONTROL) else { return };
        let of_messages = self.capability(MESSAGES).into_iter().flat_map(|at| (at..at + 16).step_by(4).rev());
        let kept = (BARS..=INTERRUPT_LINE).step_by(4).chain(of_messages).chain([COMMAND]);
        let kept = kept.map(|register| (register, self.read(register)));
        let mut before = [None; 32];
        before.iter_mut().zip(kept).for_each(|(place, register)| *place = Some(register));
        let control = self.read(power) & !(OFF | WAS_WOKEN);
        for state in [OFF, 0] {
            self.write(power, control | state);
            task::sleep_ms(WAIT_MS);
        }
        for (register, value) in before.into_iter().flatten() {
            self.write(register, if register == COMMAND { value & 0xFFFF } else { value });
        }
    }

    pub fn capabilities(self, wanted: u8) -> impl Iterator<Item = u8> {
        let has_any = self.read_part(STATUS) as u16 & HAS_CAPABILITIES != 0;
        let first = has_any.then(|| self.read(CAPABILITIES) as u8 & !3);
        let next = move |&at: &u8| Some(self.read(at).to_le_bytes()[1] & !3);
        let all = core::iter::successors(first, next).take_while(|&at| at != 0).take(MAX_CAPABILITIES);
        all.filter(move |&at| self.read(at) as u8 == wanted)
    }
}

struct All {
    devices: [Found; MAX_FOUND],
    count: usize,
}

impl All {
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
            *entry = Found {
                bus,
                slot,
                func: function,
                vendor_id: ids as u16,
                device_id: (ids >> 16) as u16,
                class_id,
                subclass,
                prog_if,
                memory_size_bits: device.memory_size_bits(),
            };
            self.count += 1;
        }
        true
    }
}

pub fn found() -> &'static [Found] {
    static ALL: Once<All> = Once::new();
    let found = ALL.get(All::scan);
    &found.devices[..found.count]
}

pub fn find_class(class: [u8; 3]) -> Option<Device> {
    found().iter().find(|found| [found.class_id, found.subclass, found.prog_if] == class).map(of)
}

pub fn find(vendor: u16, id: u16) -> Option<Device> {
    found().iter().find(|found| (found.vendor_id, found.device_id) == (vendor, id)).map(of)
}

pub fn at(bus: u8, slot: u8, function: u8) -> Device {
    Device::new(bus, slot, function)
}

pub fn of(device: &Found) -> Device {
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
            task::give_way();
        }
        self.readers.fetch_sub(1, Release);
    }
}

fn second_reader() {
    if let Some(device) = found().get(1) {
        TEST.read(of(device), TEST.expected.load(Relaxed));
    }
}

/// Two CPUs read different devices while the gap between choosing a register and reading it is held open, so a missing
/// lock hands one of them the other's answer.
pub fn self_test() {
    const STACK_SIZE: u64 = 64 * 1024;
    let [first, second, ..] = found() else {
        return log!("[ ok ] pci: config-space concurrency test skipped (<2 devices)");
    };
    let first = of(first);
    TEST.expected.store(of(second).read(IDS), Relaxed);
    let expected = first.read(IDS);
    SELECT_DELAY.store(2000, Relaxed);
    TEST.readers.store(2, Relaxed);
    if !task::new::spawn(second_reader, Plan { stack_size: STACK_SIZE, ..Plan::KERNEL }) {
        TEST.readers.fetch_sub(1, Relaxed);
    }
    TEST.read(first, expected);
    for _ in 0..Test::LONGEST_WAIT {
        if TEST.readers.load(Acquire) == 0 {
            break;
        }
        task::give_way();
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

pub fn log_devices() {
    crate::console::print(format_args!("{}", fmt::from_fn(|out| print(out))));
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
