use core::ffi::c_int;

use capi::export;

use super::pic;
use crate::bindings::acpi_madt_ioapic;
use crate::lock::Lock;
use crate::log;
use crate::memory::map_device;

const REGISTERS_SIZE: u64 = 0x20;
const VERSION: u32 = 0x01;
const FIRST_ENTRY: u32 = 0x10;
const ACTIVE_LOW: u32 = 1 << 13;
const LEVEL: u32 = 1 << 15;
const MASKED: u32 = 1 << 16;
const MOST_INPUTS: u32 = 240;
const USUAL_INPUTS: u32 = 24;

struct IoApic {
    registers: *mut u32,
    first_input: u32,
    inputs: u32,
}

// SAFETY: the registers are device memory that stays mapped on every CPU.
unsafe impl Send for IoApic {}

static IO_APIC: Lock<Option<IoApic>> = Lock::new(None);

impl IoApic {
    fn select(&self, register: u32) -> *mut u32 {
        // SAFETY: `registers` is the mapped controller: the index is its first word, the value its fifth.
        unsafe {
            self.registers.write_volatile(register);
            self.registers.add(4)
        }
    }

    fn read(&self, register: u32) -> u32 {
        // SAFETY: `select` returns the mapped value register.
        unsafe { self.select(register).read_volatile() }
    }

    fn write(&self, register: u32, value: u32) {
        // SAFETY: as in `read`.
        unsafe { self.select(register).write_volatile(value) }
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

fn start() {
    let (mut address, mut first_input) = (0, 0);
    // SAFETY: both pointers are valid for the call.
    if unsafe { acpi_madt_ioapic(&raw mut address, &raw mut first_input) } == 0 {
        return log!("[ioapic] no I/O APIC in the ACPI MADT (interrupts stay on the 8259 PIC).\n");
    }
    let start = u64::from(address);
    // SAFETY: the firmware's table says the controller's registers are at this address.
    let registers = unsafe { map_device(start..start + REGISTERS_SIZE) };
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

export! {
    fn ioapic_init() { start() }
    fn ioapic_present() -> c_int { is_present().into() }
}
