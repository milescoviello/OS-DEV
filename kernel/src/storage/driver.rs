use core::ffi::{CStr, c_int};

use disk::SECTOR;

use crate::bindings::*;
use crate::lock::TaskLock;

const CD_SECTOR: usize = 2048;
const PER_CD_SECTOR: u64 = (CD_SECTOR / SECTOR) as u64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    Ata(u8),
    Ahci(u8),
    VirtioBlk,
    Nvme,
    UsbUhci,
    UsbEhci,
    UsbXhci,
    CdRom(u8),
}

pub const ATA_NAMES: [&CStr; ATA_MAX_DRIVES as usize] = [c"ata0", c"ata1", c"ata2", c"ata3"];
const AHCI_NAMES: [&CStr; 4] = [c"ahci0", c"ahci1", c"ahci2", c"ahci3"];

pub fn for_each_present(mut found: impl FnMut(&'static CStr, Driver, u64)) {
    // SAFETY: the drivers look for their own hardware and report what they found.
    unsafe {
        ata_identify_all();
        for (name, drive) in ATA_NAMES.into_iter().zip(0..) {
            if let Some(info) = ata_drive(drive.into()).as_ref().filter(|info| info.present != 0) {
                found(name, Driver::Ata(drive), info.sectors);
            }
        }
        for (name, disk) in AHCI_NAMES.into_iter().zip(0..).take(ahci_disk_count().max(0) as usize) {
            found(name, Driver::Ahci(disk), ahci_disk_sectors(disk.into()));
        }
        for (name, driver, is_present, sectors) in [
            (c"virtio-blk", Driver::VirtioBlk, virtio_blk_present(), virtio_blk_capacity()),
            (c"nvme0n1", Driver::Nvme, nvme_present(), nvme_capacity()),
            (c"usb-storage", Driver::UsbUhci, usb_storage_present(), usb_storage_capacity()),
            (c"usb-ehci", Driver::UsbEhci, ehci_storage_present(), ehci_storage_capacity()),
            (c"usb-xhci", Driver::UsbXhci, xhci_storage_present(), xhci_storage_capacity()),
        ] {
            if is_present != 0 {
                found(name, driver, sectors);
            }
        }
        atapi_init();
        for slot in 0..ATAPI_MAX as u8 {
            if atapi_present(slot.into()) != 0 {
                found(c"cdrom", Driver::CdRom(slot), atapi_capacity512(slot.into()).into());
            }
        }
    }
}

fn read_cd(slot: u8, first: u64, out: &mut [u8]) -> Option<()> {
    static LAST: TaskLock<[u8; CD_SECTOR]> = TaskLock::new([0; CD_SECTOR]);
    let mut last = LAST.lock();
    let mut held = None;
    for (sector, out) in (first..).zip(out.as_chunks_mut::<SECTOR>().0) {
        let wanted = u32::try_from(sector / PER_CD_SECTOR).ok()?;
        if held != Some(wanted) {
            // SAFETY: the buffer has room for the one sector.
            let len = unsafe { atapi_read10(slot.into(), wanted, 1, last.as_mut_ptr(), CD_SECTOR as c_int) };
            if len < CD_SECTOR as c_int {
                return None;
            }
            held = Some(wanted);
        }
        let start = (sector % PER_CD_SECTOR) as usize * SECTOR;
        out.copy_from_slice(&last[start..start + SECTOR]);
    }
    Some(())
}

impl Driver {
    pub fn can_write(self) -> bool {
        !matches!(self, Self::CdRom(_))
    }

    pub fn read(self, first: u64, out: &mut [u8]) -> Option<()> {
        let count = (out.len() / SECTOR) as u32;
        let to = out.as_mut_ptr().cast();
        let first_u32 = u32::try_from(first).ok();
        // SAFETY: the buffer has room for `count` sectors.
        let result = unsafe {
            match self {
                Self::Ata(drive) => ata_read_drive(drive.into(), first_u32?, count, to),
                Self::Ahci(disk) => ahci_read(disk.into(), first, count, to),
                Self::VirtioBlk => virtio_blk_read(first, count, to),
                Self::Nvme => nvme_read(first, count, to),
                Self::UsbUhci => usb_storage_read(first_u32?, count, to),
                Self::UsbEhci => ehci_storage_read(first_u32?, count, to),
                Self::UsbXhci => xhci_storage_read(first_u32?, count, to),
                Self::CdRom(slot) => return read_cd(slot, first, out),
            }
        };
        (result >= 0).then_some(())
    }

    pub fn write(self, first: u64, data: &[u8]) -> Option<()> {
        let count = (data.len() / SECTOR) as u32;
        let from = data.as_ptr().cast();
        let first_u32 = u32::try_from(first).ok();
        // SAFETY: the buffer holds `count` sectors.
        let result = unsafe {
            match self {
                Self::Ata(drive) => ata_write_drive(drive.into(), first_u32?, count, from),
                Self::Ahci(disk) => ahci_write(disk.into(), first, count, from),
                Self::VirtioBlk => virtio_blk_write(first, count, from),
                Self::Nvme => nvme_write(first, count, from),
                Self::UsbUhci => usb_storage_write(first_u32?, count, from),
                Self::UsbEhci => ehci_storage_write(first_u32?, count, from),
                Self::UsbXhci => xhci_storage_write(first_u32?, count, from),
                Self::CdRom(_) => return None,
            }
        };
        (result >= 0).then_some(())
    }
}
