use super::pic;
use crate::lock::Lock;
use crate::shared::Shared;
use crate::{acpi, log};

const REGISTERS_SIZE: u64 = 0x20;
const INDEX: usize = 0x00;
const VALUE: usize = 0x10;
const VERSION: u32 = 0x01;
const FIRST_ENTRY: u32 = 0x10;
const ACTIVE_LOW: u32 = 1 << 13;
const LEVEL: u32 = 1 << 15;
const MASKED: u32 = 1 << 16;
const MOST_INPUTS: u32 = 240;
const USUAL_INPUTS: u32 = 24;
const FIRST_FOR_PCI: u32 = 16;

struct IoApic {
    registers: Shared,
    first_input: u32,
    inputs: u32,
}

static IO_APIC: Lock<Option<IoApic>> = Lock::new(None);

impl IoApic {
    fn read(&self, register: u32) -> u32 {
        self.registers.write(INDEX, register);
        self.registers.read(VALUE)
    }

    fn write(&self, register: u32, value: u32) {
        self.registers.write(INDEX, register);
        self.registers.write(VALUE, value);
    }

    /// The entry is masked before its second half changes, so that no interrupt goes to a mix of old and new.
    fn route(&self, input: u32, low: u32) {
        let Some(index) = input.checked_sub(self.first_input).filter(|&index| index < self.inputs) else { return };
        let entry = FIRST_ENTRY + 2 * index;
        self.write(entry, self.read(entry) | MASKED);
        self.write(entry + 1, 0);
        self.write(entry, low);
    }
}

pub fn is_present() -> bool {
    IO_APIC.lock().is_some()
}

pub fn route(input: u32, vector: u8, is_active_low: bool, is_level: bool) {
    if let Some(io_apic) = &*IO_APIC.lock() {
        let polarity = if is_active_low { ACTIVE_LOW } else { 0 };
        let trigger = if is_level { LEVEL } else { 0 };
        io_apic.route(input, u32::from(vector) | polarity | trigger);
    }
}

/// The highest input is the least likely to have a device.
pub fn unused_input(choice: u32) -> Option<u32> {
    let io_apic = IO_APIC.lock();
    let io_apic = io_apic.as_ref()?;
    let is_unused = |input: &u32| {
        let index = input.checked_sub(io_apic.first_input).filter(|&index| index < io_apic.inputs);
        index.is_some_and(|index| io_apic.read(FIRST_ENTRY + 2 * index) & MASKED != 0)
    };
    (FIRST_FOR_PCI..32).rev().filter(|input| choice >> input & 1 != 0).find(is_unused)
}

pub fn route_as_non_maskable(input: u32) {
    const NON_MASKABLE: u32 = 4 << 8;
    if let Some(io_apic) = &*IO_APIC.lock() {
        io_apic.route(input, NON_MASKABLE);
    }
}

pub fn mask_all() {
    if let Some(io_apic) = &*IO_APIC.lock() {
        (0..io_apic.inputs).for_each(|index| io_apic.route(io_apic.first_input + index, MASKED));
    }
}

pub fn start() {
    let Some((address, first_input)) = acpi::io_apic() else {
        return log!("[ioapic] no I/O APIC in the ACPI MADT (interrupts stay on the 8259 PIC).\n");
    };
    let start = u64::from(address);
    // SAFETY: the firmware's table says the controller's registers are at this address.
    let registers = unsafe { Shared::registers(start..start + REGISTERS_SIZE) };
    let mut io_apic = IoApic { registers, first_input, inputs: 0 };
    let version = io_apic.read(VERSION);
    let inputs = (version >> 16 & 0xFF) + 1;
    io_apic.inputs = if inputs > MOST_INPUTS { USUAL_INPUTS } else { inputs };
    (0..io_apic.inputs).for_each(|input| io_apic.route(first_input + input, MASKED));

    let probe = pic::FIRST_VECTOR as u32 | MASKED;
    io_apic.route(first_input, probe);
    let works = io_apic.read(FIRST_ENTRY) & (0xFF | MASKED) == probe;
    log!(
        "[ {} ] I/O APIC at {address:#x}: GSI base {first_input}, {} redirection entries (ver {:#x}){}\n",
        if works { "ok" } else { "!!" },
        io_apic.inputs,
        version & 0xFF,
        if works { " — routing ready (entries masked until each IRQ is routed over)" } else { " READBACK FAILED" }
    );
    *IO_APIC.lock() = Some(io_apic);
}
