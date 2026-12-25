use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use super::interrupt::{FIRST_MESSAGE, MESSAGES, install_message};
use crate::bindings::irq_handler_fn;
use crate::pci::Device;
use crate::shared::Shared;

pub use super::interrupt::message_count as count;

const MSI_X: u8 = 0x11;
const CONTROL: u8 = 0x02;
const TABLE: u8 = 0x04;
const ENABLE: u16 = 1 << 15;
const MASK_ALL: u16 = 1 << 14;
const ENTRY: u64 = 16;
const LOCAL_APIC: u32 = 0xFEE0_0000;
const NOT_MASKED: u32 = 0;

static USED: AtomicUsize = AtomicUsize::new(0);

fn new_vector(handler: irq_handler_fn) -> Option<usize> {
    let next = |used| (used < MESSAGES).then_some(used + 1);
    let vector = FIRST_MESSAGE + USED.try_update(Relaxed, Relaxed, next).ok()?;
    install_message(vector, handler);
    Some(vector)
}

pub fn connect(device: Device, index: u32, handler: irq_handler_fn) -> Option<usize> {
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
    let address = LOCAL_APIC | (super::this() as u32) << 12;
    // The last word takes the mask off, so it is written when the others are ready.
    for (word, value) in [address, 0, vector as u32, NOT_MASKED].into_iter().enumerate() {
        entry.write(word * size_of::<u32>(), value);
    }
    device.write_u16(capability + CONTROL, (control | ENABLE) & !MASK_ALL);
    Some(vector)
}
