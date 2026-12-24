use core::ffi::c_int;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use capi::export;

use super::interrupt::{FIRST_MESSAGE, MESSAGES, install_message};
use crate::bindings::{irq_handler_fn, pci_device_t, smp_current_cpu};
use crate::memory::map_device;
use crate::pci::{self, Device};

const MSI_X: u8 = 0x11;
const CONTROL: u8 = 0x02;
const TABLE: u8 = 0x04;
const ENABLE: u16 = 1 << 15;
const MASK_ALL: u16 = 1 << 14;
const LOCAL_APIC: u32 = 0xFEE0_0000;
const NOT_MASKED: u32 = 0;

type Entry = [u32; 4];

static USED: AtomicUsize = AtomicUsize::new(0);

struct Table {
    device: Device,
    capability: u8,
}

impl Table {
    fn of(device: &pci_device_t) -> Option<Self> {
        let device = pci::of(device);
        Some(Self { device, capability: device.capability(MSI_X)? })
    }

    fn control(&self) -> u16 {
        self.device.read_u16(self.capability + CONTROL)
    }

    fn len(&self) -> u32 {
        u32::from(self.control() & 0x7FF) + 1
    }

    fn route(&self, index: u32, vector: u8) -> Option<()> {
        if index >= self.len() {
            return None;
        }
        let place = self.device.read(self.capability + TABLE);
        let table = self.device.memory((place & 7) as u8)? + u64::from(place & !7);
        let start = table + u64::from(index) * size_of::<Entry>() as u64;
        // SAFETY: the device says its table is here, and `index` is inside it.
        let entry = unsafe { map_device::<u32>(start..start + size_of::<Entry>() as u64) };
        // SAFETY: only reads which CPU runs this.
        let cpu = unsafe { smp_current_cpu() } as u32;
        for (word, value) in [LOCAL_APIC | cpu << 12, 0, vector.into(), NOT_MASKED].into_iter().enumerate() {
            // SAFETY: an entry is four words, and it is unmasked last.
            unsafe { entry.add(word).write_volatile(value) };
        }
        self.device.write_u16(self.capability + CONTROL, (self.control() | ENABLE) & !MASK_ALL);
        Some(())
    }
}

fn new_vector(handler: irq_handler_fn) -> Option<usize> {
    let next = |used| (used < MESSAGES).then_some(used + 1);
    let vector = FIRST_MESSAGE + USED.try_update(Relaxed, Relaxed, next).ok()?;
    install_message(vector, handler);
    Some(vector)
}

export! {
    fn msi_alloc_vector(handler: irq_handler_fn) -> c_int { new_vector(handler).map_or(-1, |vector| vector as c_int) }
}

export! {
    unsafe fn msi_x_available(device: *const pci_device_t, len: *mut c_int) -> c_int {
        let Some(table) = Table::of(&*device) else { return 0 };
        if let Some(len) = len.as_mut() {
            *len = table.len() as c_int;
        }
        1
    }
    unsafe fn msi_x_route(device: *const pci_device_t, index: c_int, vector: u8) -> c_int {
        let is_routed = u32::try_from(index).ok().and_then(|index| Table::of(&*device)?.route(index, vector));
        if is_routed.is_some() { 0 } else { -1 }
    }
}
