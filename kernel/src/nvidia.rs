use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{c_int, c_void};
use core::fmt::Arguments;
use core::hint::spin_loop;
use core::time::Duration;

use capi::export;
use nvidia::{Card, Description, Driver, Files, Setup};

use crate::log;
use crate::once::Once;
use crate::pci::{self, Device};
use crate::processes::load::read_whole;
use crate::shared::Shared;
use crate::task::new::{Plan, create};
use crate::task::sleep_ms;
use crate::timer::{ms, ns};

const VENDOR: u16 = 0x10DE;
const DISPLAY: u8 = 0x03;
const IDS: u8 = 0x00;
const ROM_CONTROL: u8 = 0x50;
const HAS_ROM_SHADOW: u16 = 1;
const MOST_REGISTER_BYTES: u64 = 16 << 20;
const USED_MEMORY_BYTES: u64 = 0x2_0000;

const FIRMWARE: &[u8] = b"/disk2/lib/firmware/nvidia/gp108/";
const FILES_MS: u64 = 120_000;
const LOOK_AGAIN_MS: u64 = 100;
const STACK_BYTES: u64 = 64 * 1024;

pub struct Started {
    pub device: Device,
    pub ids: u32,
    pub description: Description,
}

static STARTED: Once<Started> = Once::new();

pub fn started() -> Option<&'static Started> {
    STARTED.done()
}

struct Registers {
    device: Device,
    registers: Shared,
    memory: Option<Shared>,
}

impl Card for Registers {
    fn read(&mut self, register: u32) -> u32 {
        self.registers.read(register as usize)
    }

    fn write(&mut self, register: u32, value: u32) {
        self.registers.write(register as usize, value);
    }

    fn read_byte(&mut self, register: u32) -> u8 {
        self.registers.read(register as usize)
    }

    fn write_byte(&mut self, register: u32, value: u8) {
        self.registers.write(register as usize, value);
    }

    fn read_memory(&mut self, offset: u32) -> u32 {
        self.memory.as_ref().map_or(u32::MAX, |memory| memory.read(offset as usize))
    }

    fn write_memory(&mut self, offset: u32, value: u32) {
        if let Some(memory) = &self.memory {
            memory.write(offset as usize, value);
        }
    }

    fn replace_rom_shadow(&mut self, is_on: bool) -> bool {
        let before = self.device.read_u16(ROM_CONTROL);
        self.device.write_u16(ROM_CONTROL, before & !HAS_ROM_SHADOW | u16::from(is_on));
        before & HAS_ROM_SHADOW != 0
    }

    fn wait(&mut self, time: Duration) {
        let end = ns() + time.as_nanos() as u64;
        while ns() < end {
            spin_loop();
        }
    }

    fn microseconds(&mut self) -> u64 {
        ns() / 1000
    }

    fn log(&mut self, message: Arguments) {
        log!("[nv] {message}");
    }
}

struct Firmware;

impl Files for Firmware {
    fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        read_whole(&[FIRMWARE, name.as_bytes()].concat())
    }
}

/// # Safety
/// `driver` comes from `Box::into_raw`, and nothing else uses it.
unsafe extern "C" fn start_graphics(driver: *mut c_void) {
    // SAFETY: passed on to the caller.
    let mut driver = unsafe { Box::from_raw(driver.cast::<Driver>()) };
    let end = ms() + FILES_MS;
    while Firmware.read("acr/bl.bin").is_none() {
        if ms() >= end {
            log!("[nv] there is no firmware at {}", FIRMWARE.escape_ascii());
            return;
        }
        sleep_ms(LOOK_AGAIN_MS);
    }
    driver.start_graphics(&mut Firmware);
}

fn start(may_write: bool) -> Option<()> {
    let is_card = |found: &&_| {
        let found: &crate::bindings::pci_device_t = found;
        (found.vendor_id, found.class_id) == (VENDOR, DISPLAY)
    };
    let device = pci::of(pci::found().iter().find(is_card)?);
    let window = |bar, most: u64| {
        let (start, bytes) = (device.memory_64(bar)?, device.memory_size(bar)?);
        // SAFETY: the card says that its registers and its memory are here, and it does not write to the PC's memory.
        Some((unsafe { Shared::registers(start..start + bytes.min(most)) }, bytes))
    };
    let Some((registers, _)) = window(0, MOST_REGISTER_BYTES) else {
        log!("[nv] the card's registers have no address");
        return None;
    };
    let (memory, memory_window) = window(1, USED_MEMORY_BYTES).unzip();
    let ids = device.read(IDS);
    let setup = Setup { may_write, ids, memory_window: memory_window.unwrap_or(0) };
    let driver = Driver::start(Box::new(Registers { device, registers, memory }), &setup)?;
    let description = driver.description();
    if description.has_started {
        STARTED.get(|| Started { device, ids, description });
        let driver = Box::into_raw(Box::new(driver));
        // SAFETY: the task owns the driver from here on.
        unsafe { create(start_graphics, driver.cast(), Plan { stack_size: STACK_BYTES, ..Plan::KERNEL }) };
    }
    Some(())
}

export! {
    fn nvidia_start(may_write: c_int) {
        if start(may_write != 0).is_none() {
            log!("[nv] no NVIDIA card to drive");
        }
    }
}
