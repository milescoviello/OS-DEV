use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use super::interrupt::{FIRST_MESSAGE, MESSAGES, install_message};
use super::local_apic;
use crate::cpu::interrupt::Handler;
use crate::pci::Device;
use crate::shared::Shared;

pub use super::interrupt::message_count as count;

const MSI: u8 = 0x05;
const ADDRESS: u8 = 0x04;
const IS_ON: u16 = 1 << 0;
const HOW_MANY: u16 = 7 << 4;
const HAS_LONG_ADDRESS: u16 = 1 << 7;

const MSI_X: u8 = 0x11;
const CONTROL: u8 = 0x02;
const TABLE: u8 = 0x04;
const ENABLE: u16 = 1 << 15;
const MASK_ALL: u16 = 1 << 14;
const ENTRY: u64 = 16;
const LOCAL_APIC: u32 = 0xFEE0_0000;
const NOT_MASKED: u32 = 0;

static USED: AtomicUsize = AtomicUsize::new(0);

fn new_vector(handler: Handler) -> Option<usize> {
    let next = |used| (used < MESSAGES).then_some(used + 1);
    let vector = FIRST_MESSAGE + USED.try_update(Relaxed, Relaxed, next).ok()?;
    install_message(vector, handler);
    Some(vector)
}

fn address_of_this_cpu() -> u32 {
    LOCAL_APIC | (local_apic::id() as u32) << 12
}

pub fn connect_only(device: Device, handler: Handler) -> Option<usize> {
    let capability = device.capability(MSI)?;
    let control = device.read_u16(capability + CONTROL);
    let vector = new_vector(handler)?;
    device.write(capability + ADDRESS, address_of_this_cpu());
    let mut data = capability + ADDRESS + 4;
    if control & HAS_LONG_ADDRESS != 0 {
        device.write(data, 0);
        data += 4;
    }
    device.write_u16(data, vector as u16);
    device.write_u16(capability + CONTROL, control & !HOW_MANY | IS_ON);
    Some(vector)
}

pub fn connect(device: Device, index: u32, handler: Handler) -> Option<usize> {
    let capability = device.capability(MSI_X)?;
    let control = device.read_u16(capability + CONTROL);
    if index > u32::from(control & 0x7FF) {
        return None;
    }
    let place = device.read(capability + TABLE);
    let start = device.memory((place & 7) as u8)? + u64::from(place & !7) + u64::from(index) * ENTRY;
    // SAFETY: the device says its table is here, and `index` is inside it.
    let entry = unsafe { Shared::registers(start..start + ENTRY) };
    let vector = new_vector(handler)?;
    // The last word takes the mask off, so it is written when the others are ready.
    for (word, value) in [address_of_this_cpu(), 0, vector as u32, NOT_MASKED].into_iter().enumerate() {
        entry.write(word * size_of::<u32>(), value);
    }
    device.write_u16(capability + CONTROL, (control | ENABLE) & !MASK_ALL);
    Some(vector)
}
