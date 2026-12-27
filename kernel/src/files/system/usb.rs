use alloc::format;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use usb::hub::Speed;

use super::tree::{Item, Kind, items};
use super::window::Window;
use crate::usb::xhci::{self, Shown};

const HOME: &str = "devices/pci0000:00/usb1";
const DEVICE_LEN: usize = 18;
const FILES: [&str; 25] = [
    "bConfigurationValue",
    "bDeviceClass",
    "bDeviceProtocol",
    "bDeviceSubClass",
    "bMaxPacketSize0",
    "bMaxPower",
    "bNumConfigurations",
    "bNumInterfaces",
    "bcdDevice",
    "bmAttributes",
    "busnum",
    "configuration",
    "descriptors",
    "devnum",
    "idProduct",
    "idVendor",
    "manufacturer",
    "maxchild",
    "product",
    "rx_lanes",
    "serial",
    "speed",
    "tx_lanes",
    "uevent",
    "version",
];

fn device(name: &str) -> Option<Shown> {
    xhci::shown().into_iter().find(|device| device.name == name)
}

pub fn links() -> Vec<Item> {
    let link = |device: Shown| {
        let kind = Kind::Link(format!("../../../{HOME}/{}", device.name));
        Item { name: device.name, kind }
    };
    xhci::shown().into_iter().map(link).collect()
}

pub fn inside(directory: &[&str]) -> Option<Vec<Item>> {
    Some(match directory {
        [] => items(&Kind::Directory, xhci::shown().into_iter().map(|device| device.name)),
        [name] => {
            device(name)?;
            let mut inside = items(&Kind::File, FILES);
            inside.push(Item { name: "subsystem".into(), kind: Kind::Link("../../../../bus/usb".into()) });
            inside
        }
        _ => return None,
    })
}

pub fn print(out: &mut Window, parts: &[&str]) -> fmt::Result {
    let &[name, file] = parts else { return Err(fmt::Error) };
    let device = device(name).ok_or(fmt::Error)?;
    let byte = |at: usize| device.descriptors.get(at).copied().unwrap_or(0);
    let word = |at: usize| u16::from_le_bytes([byte(at), byte(at + 1)]);
    let megabits = match device.speed {
        Speed::Low => "1.5",
        Speed::Full => "12",
        Speed::High => "480",
        Speed::Super => "5000",
    };
    match file {
        "descriptors" => out.add(&device.descriptors),
        "idVendor" => writeln!(out, "{:04x}", word(8)),
        "idProduct" => writeln!(out, "{:04x}", word(10)),
        "bcdDevice" => writeln!(out, "{:04x}", word(12)),
        "bDeviceClass" => writeln!(out, "{:02x}", byte(4)),
        "bDeviceSubClass" => writeln!(out, "{:02x}", byte(5)),
        "bDeviceProtocol" => writeln!(out, "{:02x}", byte(6)),
        "bMaxPacketSize0" => writeln!(out, "{}", byte(7)),
        "bNumConfigurations" => writeln!(out, "{}", byte(17)),
        "bNumInterfaces" => writeln!(out, "{:2}", byte(DEVICE_LEN + 4)),
        "bConfigurationValue" => writeln!(out, "{}", byte(DEVICE_LEN + 5)),
        "bmAttributes" => writeln!(out, "{:02x}", byte(DEVICE_LEN + 7)),
        "bMaxPower" => {
            let step = if matches!(device.speed, Speed::Super) { 8 } else { 2 };
            writeln!(out, "{}mA", u16::from(byte(DEVICE_LEN + 8)) * step)
        }
        "configuration" => writeln!(out),
        "maxchild" => writeln!(out, "{}", device.ports),
        "rx_lanes" | "tx_lanes" => writeln!(out, "1"),
        "version" => writeln!(out, "{:2x}.{:02x}", byte(3), byte(2)),
        "busnum" => writeln!(out, "1"),
        "devnum" => writeln!(out, "{}", device.number),
        "speed" => writeln!(out, "{megabits}"),
        "manufacturer" => writeln!(out, "{}", device.maker),
        "product" => writeln!(out, "{}", device.product),
        "serial" => writeln!(out, "{}", device.serial),
        _ => {
            const MAJOR: u32 = 189;
            let number = u32::from(device.number);
            writeln!(out, "MAJOR={MAJOR}\nMINOR={}\nDEVNAME=bus/usb/001/{number:03}", number - 1)?;
            writeln!(out, "DEVTYPE=usb_device\nDRIVER=usb\nPRODUCT={:x}/{:x}/{:x}", word(8), word(10), word(12))?;
            writeln!(out, "TYPE={}/{}/{}\nBUSNUM=001\nDEVNUM={number:03}", byte(4), byte(5), byte(6))
        }
    }
}
