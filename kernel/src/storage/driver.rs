use core::ffi::CStr;

use disk::SECTOR;

use super::{ahci, ata, cd, nvme};
use crate::bindings::*;
use crate::virtio::block as virtio_block;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    Ata(ata::Drive),
    Ahci(usize),
    VirtioBlk,
    Nvme,
    UsbUhci,
    UsbEhci,
    UsbXhci,
    CdRom(ata::Drive),
}

const ATA_NAMES: [&CStr; ata::Drive::ALL.len()] = [c"ata0", c"ata1", c"ata2", c"ata3"];
const AHCI_NAMES: [&CStr; 4] = [c"ahci0", c"ahci1", c"ahci2", c"ahci3"];

pub fn for_each_present(mut found: impl FnMut(&'static CStr, Driver, u64)) {
    for (name, drive) in ATA_NAMES.into_iter().zip(ata::Drive::ALL) {
        if let Some(info) = ata::info(drive) {
            found(name, Driver::Ata(drive), info.sectors);
        }
    }
    for (disk, name) in AHCI_NAMES.into_iter().enumerate() {
        if let Some(sectors) = ahci::sectors(disk) {
            found(name, Driver::Ahci(disk), sectors);
        }
    }
    if let Some(sectors) = virtio_block::sectors() {
        found(c"virtio-blk", Driver::VirtioBlk, sectors);
    }
    if let Some(sectors) = nvme::sectors() {
        found(c"nvme0n1", Driver::Nvme, sectors);
    }
    // SAFETY: the drivers only report what they found.
    let usb = unsafe {
        [
            (c"usb-storage", Driver::UsbUhci, usb_storage_present(), usb_storage_capacity()),
            (c"usb-ehci", Driver::UsbEhci, ehci_storage_present(), ehci_storage_capacity()),
            (c"usb-xhci", Driver::UsbXhci, xhci_storage_present(), xhci_storage_capacity()),
        ]
    };
    for (name, driver, _, sectors) in usb.into_iter().filter(|&(_, _, is_present, _)| is_present != 0) {
        found(name, driver, sectors);
    }
    for drive in ata::Drive::ALL {
        if let Some(sectors) = cd::sectors(drive) {
            found(c"cdrom", Driver::CdRom(drive), sectors);
        }
    }
}

impl Driver {
    pub fn can_write(self) -> bool {
        !matches!(self, Self::CdRom(_))
    }

    pub fn read(self, first: u64, out: &mut [u8]) -> Option<()> {
        let read_usb = match self {
            Self::Ata(drive) => return ata::read(drive, first, out),
            Self::Ahci(disk) => return ahci::read(disk, first, out),
            Self::VirtioBlk => return virtio_block::read(first, out),
            Self::Nvme => return nvme::read(first, out),
            Self::CdRom(drive) => return cd::read(drive, first, out),
            Self::UsbUhci => usb_storage_read,
            Self::UsbEhci => ehci_storage_read,
            Self::UsbXhci => xhci_storage_read,
        };
        let (first, count) = (u32::try_from(first).ok()?, (out.len() / SECTOR) as u32);
        // SAFETY: the buffer has room for `count` sectors.
        (unsafe { read_usb(first, count, out.as_mut_ptr().cast()) } >= 0).then_some(())
    }

    pub fn write(self, first: u64, data: &[u8]) -> Option<()> {
        let write_usb = match self {
            Self::Ata(drive) => return ata::write(drive, first, data),
            Self::Ahci(disk) => return ahci::write(disk, first, data),
            Self::VirtioBlk => return virtio_block::write(first, data),
            Self::Nvme => return nvme::write(first, data),
            Self::CdRom(_) => return None,
            Self::UsbUhci => usb_storage_write,
            Self::UsbEhci => ehci_storage_write,
            Self::UsbXhci => xhci_storage_write,
        };
        let (first, count) = (u32::try_from(first).ok()?, (data.len() / SECTOR) as u32);
        // SAFETY: the buffer holds `count` sectors.
        (unsafe { write_usb(first, count, data.as_ptr().cast()) } >= 0).then_some(())
    }
}
