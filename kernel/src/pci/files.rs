use core::ffi::{c_char, c_int};
use core::fmt::{self, Write};

use capi::export;
use capi::memory::text;

use super::{BARS, CLASS, Device, IDS, INTERRUPT_LINE, NO_DEVICE, found};
use crate::bindings::pci_device_t;
use crate::text::print_to;

const MOST_LISTED: usize = 64;

fn hex(digits: &[u8]) -> Option<u8> {
    digits.iter().try_fold(0, |value, &digit| Some(value << 4 | char::from(digit).to_digit(16)? as u8))
}

fn device_and_field(name: &[u8]) -> Option<(Device, &[u8])> {
    match name {
        &[b1, b0, b':', s1, s0, b'.', function, b'/', ref field @ ..] => {
            Some((Device::new(hex(&[b1, b0])?, hex(&[s1, s0])?, hex(&[function])?), field))
        }
        _ => None,
    }
}

fn print_list(devices: &[pci_device_t], out: &mut impl Write) -> fmt::Result {
    writeln!(out, "  BDF       VEND:DEV   CLASS")?;
    devices.iter().take(MOST_LISTED).try_for_each(|device| {
        writeln!(
            out,
            "  {:02x}:{:02x}.{}  {:04x}:{:04x}  {:02x}:{:02x}:{:02x}",
            device.bus,
            device.slot,
            device.func,
            device.vendor_id,
            device.device_id,
            device.class_id,
            device.subclass,
            device.prog_if
        )
    })
}

#[derive(Clone, Copy)]
enum Field {
    Vendor,
    Device,
    Class,
    Interrupt,
    Bars,
    Config,
}

impl Field {
    fn of(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"vendor" => Self::Vendor,
            b"device" => Self::Device,
            b"class" => Self::Class,
            b"irq" => Self::Interrupt,
            b"bars" => Self::Bars,
            b"config" => Self::Config,
            _ => return None,
        })
    }

    fn print(self, read: impl Fn(u8) -> u32, out: &mut impl Write) -> fmt::Result {
        match self {
            Self::Vendor => write!(out, "0x{:04x}", read(IDS) as u16)?,
            Self::Device => write!(out, "0x{:04x}", read(IDS) >> 16)?,
            Self::Class => {
                let [_, prog_if, subclass, class] = read(CLASS).to_le_bytes();
                write!(out, "{class:02x}:{subclass:02x}:{prog_if:02x}")?;
            }
            Self::Interrupt => write!(out, "{}", read(INTERRUPT_LINE) as u8)?,
            Self::Bars => {
                (0..6).try_for_each(|index| writeln!(out, "bar{index}=0x{:08x}", read(BARS + 4 * index)))?;
            }
            Self::Config => {
                for row in (0..=0xF0).step_by(16) {
                    write!(out, "{row:02x}: ")?;
                    (0..16).step_by(4).try_for_each(|column| write!(out, "{:08x} ", read(row + column)))?;
                    writeln!(out)?;
                }
            }
        }
        writeln!(out)
    }
}

export! {
    unsafe fn pcifs_read(name: *const c_char, out: *mut c_char, size: c_int) -> c_int {
        let name = if name.is_null() { &[] } else { text(name) };
        if name.is_empty() {
            return print_to(out, size, |out| print_list(found(), out));
        }
        let wanted = device_and_field(name).and_then(|(device, field)| Some((device, Field::of(field)?)));
        match wanted {
            Some((device, field)) if device.read(IDS) as u16 != NO_DEVICE => {
                print_to(out, size, |out| field.print(|register| device.read(register), out))
            }
            _ => -1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::Recording;

    fn made_up(device: u32, register: u8) -> u32 {
        (device << 8 | u32::from(register)).wrapping_mul(0x9E37_79B1).rotate_left(7)
    }

    #[test]
    fn the_files_of_a_device_read_as_in_the_c() {
        let mut recording = Recording::open("pci_files");
        for name in
            ["00:00.0/vendor", "00:1f.3/device", "02:1F.7/class", "ff:0a.1/irq", "00:02.0/bars", "00:03.0/config"]
        {
            let (device, field) = device_and_field(name.as_bytes()).unwrap();
            let mut out = String::new();
            Field::of(field).unwrap().print(|register| made_up(device.0, register), &mut out).unwrap();
            recording.check(name, out.as_bytes());
        }
        for name in ["", "00:00.0", "00:00.0/", "00:00.0/vendors", "0g:00.0/vendor", "00.00.0/vendor", "00:00.0/bar"] {
            assert!(device_and_field(name.as_bytes()).and_then(|(_, field)| Field::of(field)).is_none(), "{name}");
        }
        let devices: Vec<_> = (0..70)
            .map(|i| pci_device_t {
                bus: i / 32,
                slot: i % 32,
                func: i % 8,
                vendor_id: 0x8000 + u16::from(i),
                device_id: 0x100 * u16::from(i),
                class_id: i,
                subclass: i + 1,
                prog_if: i + 2,
                valid: 1,
            })
            .collect();
        let mut out = String::new();
        print_list(&devices, &mut out).unwrap();
        recording.check("list", out.as_bytes());
        recording.finish();
    }
}
