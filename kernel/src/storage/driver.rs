use core::ffi::CStr;

use super::{ahci, ata, cd, loops, nvme, removable, sdhci};
use crate::usb::{EHCI, UHCI, xhci};
use crate::virtio::block as virtio_block;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    Ata(ata::Drive),
    Ahci(usize),
    VirtioBlk,
    Nvme,
    UsbUhci,
    UsbEhci,
    UsbXhci(usize),
    SdCard(usize),
    CdRom(ata::Drive),
    Loop(usize),
}

const ATA_NAMES: [&CStr; ata::Drive::ALL.len()] = [c"ata0", c"ata1", c"ata2", c"ata3"];
const XHCI_NAMES: [&CStr; xhci::MOST_DISKS] = [c"usb-xhci", c"usb-xhci1", c"usb-xhci2", c"usb-xhci3"];
const CARD_NAMES: [&CStr; removable::MOST] = [c"sd-card", c"sd-card1", c"sd-card2", c"sd-card3"];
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
    for (name, driver, sectors) in
        [(c"usb-storage", Driver::UsbUhci, UHCI.sectors()), (c"usb-ehci", Driver::UsbEhci, EHCI.sectors())]
    {
        if let Some(sectors) = sectors {
            found(name, driver, sectors);
        }
    }
    for (disk, name) in XHCI_NAMES.into_iter().enumerate() {
        if let Some(sectors) = xhci::sectors(disk) {
            found(name, Driver::UsbXhci(disk), sectors);
        }
    }
    for (card, name) in CARD_NAMES.into_iter().enumerate() {
        if let Some(sectors) = sdhci::sectors(card) {
            found(name, Driver::SdCard(card), sectors);
        }
    }
    for drive in ata::Drive::ALL {
        if let Some(sectors) = cd::sectors(drive) {
            found(c"cdrom", Driver::CdRom(drive), sectors);
        }
    }
    for (number, name) in loops::NAMES.into_iter().enumerate() {
        if let Some(sectors) = loops::sectors(number) {
            found(name, Driver::Loop(number), sectors);
        }
    }
}

impl Driver {
    pub fn can_write(self) -> bool {
        match self {
            Self::CdRom(_) => false,
            Self::SdCard(card) => sdhci::may_write(card),
            Self::Loop(number) => loops::can_write(number),
            _ => true,
        }
    }

    pub fn read(self, first: u64, out: &mut [u8]) -> Option<()> {
        match self {
            Self::Ata(drive) => ata::read(drive, first, out),
            Self::Ahci(disk) => ahci::read(disk, first, out),
            Self::VirtioBlk => virtio_block::read(first, out),
            Self::Nvme => nvme::read(first, out),
            Self::UsbUhci => UHCI.read(first, out),
            Self::UsbEhci => EHCI.read(first, out),
            Self::UsbXhci(disk) => xhci::read(disk, first, out),
            Self::SdCard(card) => sdhci::read(card, first, out),
            Self::CdRom(drive) => cd::read(drive, first, out),
            Self::Loop(number) => loops::read(number, first, out),
        }
    }

    pub fn write(self, first: u64, data: &[u8]) -> Option<()> {
        match self {
            Self::Ata(drive) => ata::write(drive, first, data),
            Self::Ahci(disk) => ahci::write(disk, first, data),
            Self::VirtioBlk => virtio_block::write(first, data),
            Self::Nvme => nvme::write(first, data),
            Self::UsbUhci => UHCI.write(first, data),
            Self::UsbEhci => EHCI.write(first, data),
            Self::UsbXhci(disk) => xhci::write(disk, first, data),
            Self::SdCard(card) if sdhci::may_write(card) => sdhci::write(card, first, data),
            Self::Loop(number) => loops::write(number, first, data),
            Self::SdCard(_) | Self::CdRom(_) => None,
        }
    }
}
