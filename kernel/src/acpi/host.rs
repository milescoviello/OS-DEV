use alloc::string::String;
use alloc::vec::Vec;
use core::mem::take;

use acpi::{Host, Space};

use super::controller::Controller;
use crate::memory::{PAGE, map_device, window};
use crate::port::Port;
use crate::start::next;
use crate::task::sleep_ms;
use crate::timer::{self, poll};
use crate::{log, pci};

const NS_PER_US: u64 = 1000;
const US_PER_MS: u64 = 1000;
/// The interrupt controllers, the timer and the way to the PCI settings belong to the kernel.
const PORTS_OF_THE_KERNEL: [core::ops::Range<u64>; 4] = [0x20..0x22, 0x40..0x44, 0xA0..0xA2, 0xCF8..0xD00];
const PCI_REGISTERS: u64 = 0x100;

#[derive(Default)]
pub struct Hardware {
    pub controller: Option<Controller>,
    mapped: Vec<u64>,
    notices: Vec<(String, u64)>,
}

impl Hardware {
    pub fn take_notices(&mut self) -> Vec<(String, u64)> {
        take(&mut self.notices)
    }

    /// Memory that the kernel gives to programs is none of the firmware's business.
    fn memory(&mut self, address: u64, bytes: u64) -> Option<u64> {
        let end = address.checked_add(bytes)?;
        if next::is_usable_memory(&(address..end)) || !address.is_multiple_of(bytes) {
            return None;
        }
        let page = address & !(PAGE - 1);
        if !next::is_firmware_memory(address) && !self.mapped.contains(&page) {
            self.mapped.try_reserve(1).ok()?;
            // SAFETY: this is no ordinary memory, so it holds the registers that the firmware's program asks for.
            unsafe { map_device::<u8>(page..page + PAGE) };
            self.mapped.push(page);
        }
        Some(address)
    }

    fn is_allowed(address: u64, bytes: usize) -> bool {
        let end = address + bytes as u64;
        end <= 0x1_0000 && !PORTS_OF_THE_KERNEL.iter().any(|own| address < own.end && own.start < end)
    }
}

fn pci_register(space: Space, address: u64) -> Option<(pci::Device, u8)> {
    let Space::Pci { bus, slot, function } = space else { return None };
    (address < PCI_REGISTERS).then(|| (pci::at(bus, slot, function), address as u8))
}

impl Host for Hardware {
    fn read(&mut self, space: Space, address: u64, bytes: usize) -> Option<u64> {
        match space {
            Space::Memory => {
                let address = self.memory(address, bytes as u64)?;
                // SAFETY: `memory` made sure that this is mapped, aligned and not the kernel's own.
                Some(unsafe {
                    match bytes {
                        1 => window::<u8>(address).read_volatile().into(),
                        2 => window::<u16>(address).read_volatile().into(),
                        4 => window::<u32>(address).read_volatile().into(),
                        _ => window::<u64>(address).read_volatile(),
                    }
                })
            }
            Space::Ports => {
                if !Self::is_allowed(address, bytes) {
                    return None;
                }
                let port = address as u16;
                // SAFETY: the firmware's own program reads this port, and it is none of the kernel's.
                Some(unsafe {
                    match bytes {
                        1 => Port::<u8>::new(port).read().into(),
                        2 => Port::<u16>::new(port).read().into(),
                        _ => Port::<u32>::new(port).read().into(),
                    }
                })
            }
            Space::Pci { .. } => {
                let (device, register) = pci_register(space, address)?;
                let whole = device.read(register & !3) >> (u32::from(register & 3) * 8);
                Some(match bytes {
                    1 => u64::from(whole as u8),
                    2 => u64::from(whole as u16),
                    _ => whole.into(),
                })
            }
            Space::Controller => self.controller.as_ref()?.read(address as u8).map(u64::from),
        }
    }

    fn write(&mut self, space: Space, address: u64, bytes: usize, value: u64) -> Option<()> {
        match space {
            Space::Memory => {
                let address = self.memory(address, bytes as u64)?;
                // SAFETY: as in `read`.
                unsafe {
                    match bytes {
                        1 => window::<u8>(address).write_volatile(value as u8),
                        2 => window::<u16>(address).write_volatile(value as u16),
                        4 => window::<u32>(address).write_volatile(value as u32),
                        _ => window::<u64>(address).write_volatile(value),
                    }
                }
            }
            Space::Ports => {
                if !Self::is_allowed(address, bytes) {
                    return None;
                }
                let port = address as u16;
                // SAFETY: as in `read`.
                unsafe {
                    match bytes {
                        1 => Port::<u8>::new(port).write(value as u8),
                        2 => Port::<u16>::new(port).write(value as u16),
                        _ => Port::<u32>::new(port).write(value as u32),
                    }
                }
            }
            Space::Pci { .. } => {
                let (device, register) = pci_register(space, address)?;
                match bytes {
                    1 => {
                        let shift = u32::from(register & 1) * 8;
                        let before = device.read_u16(register & !1) & !(0xFF << shift);
                        device.write_u16(register & !1, before | (value as u16 & 0xFF) << shift);
                    }
                    2 => device.write_u16(register, value as u16),
                    _ => device.write(register, value as u32),
                }
            }
            Space::Controller => self.controller.as_ref()?.write(address as u8, value as u8)?,
        }
        Some(())
    }

    fn wait_us(&mut self, us: u64) {
        if us >= US_PER_MS {
            return sleep_ms(us.div_ceil(US_PER_MS));
        }
        let end = timer::ns() + us * NS_PER_US;
        poll(1, || (timer::ns() >= end).then_some(()));
    }

    fn now_in_100_ns(&mut self) -> u64 {
        timer::ns() / 100
    }

    fn notify(&mut self, path: &str, value: u64) {
        if self.notices.try_reserve(1).is_ok() {
            self.notices.push((path.into(), value));
        } else {
            log!("[acpi] no memory for a notice from {path}");
        }
    }
}
