use usb::handover::{BY_FIRMWARE, BY_SYSTEM, IS_LEGACY_SUPPORT, capabilities, without_firmware_interrupts};

use crate::log;
use crate::pci::Device;
use crate::shared::Shared;
use crate::timer::poll;

const INTEL: u16 = 0x8086;

fn take(name: &str, read: impl Fn() -> u32, write: impl Fn(u32)) {
    const MOST_MS: u64 = 1000;
    write(read() | BY_SYSTEM);
    if poll(MOST_MS, || (read() & BY_FIRMWARE == 0).then_some(())).is_none() {
        log!("[{name}] the firmware keeps the controller, so it is taken away");
        write(read() & !BY_FIRMWARE);
    }
}

/// Until this is done, the firmware's own interrupts reach the controller behind the driver's back.
pub fn take_ehci(device: Device, first: u8) {
    let next = |&at: &u8| Some(device.read(at).to_le_bytes()[1]);
    let usable = |&at: &u8| at >= 0x40 && at % 4 == 0;
    const MOST: usize = 48;
    let mut all = core::iter::successors(Some(first), next).take_while(usable).take(MOST);
    if let Some(at) = all.find(|&at| device.read(at) as u8 == IS_LEGACY_SUPPORT) {
        take("ehci", || device.read(at), |value| device.write(at, value));
        device.write(at + 4, 0);
    }
}

pub fn take_xhci(registers: &Shared, features: u32) {
    let read = |at: usize| registers.read::<u32>(at);
    let is_inside = |at: usize| at + 8 <= registers.len();
    let mut all = capabilities(features, |at| is_inside(at).then(|| read(at)));
    if let Some((at, _)) = all.find(|&(_, value)| value as u8 == IS_LEGACY_SUPPORT) {
        take("xhci", || read(at), |value| registers.write(at, value));
        registers.write(at + 4, without_firmware_interrupts(read(at + 4)));
    }
}

/// Intel's chips of 2012 to 2015 have two controllers for the same sockets, and the older one gets them after a reset.
/// The masks say which sockets can move.
pub fn give_sockets_to_xhci(device: Device) {
    const USB_2: u8 = 0xD0;
    const USB_2_MASK: u8 = 0xD4;
    const USB_3: u8 = 0xD8;
    const USB_3_MASK: u8 = 0xDC;
    let has_both = crate::pci::find_class(super::ehci::CLASS).is_some_and(|other| other.read_u16(0) == INTEL);
    if device.read_u16(0) != INTEL || !has_both {
        return;
    }
    for (sockets, mask) in [(USB_3, USB_3_MASK), (USB_2, USB_2_MASK)] {
        device.write(sockets, device.read(mask));
    }
    log!("[xhci] has sockets {:#x} for USB 2 and {:#x} for USB 3", device.read(USB_2), device.read(USB_3));
}
