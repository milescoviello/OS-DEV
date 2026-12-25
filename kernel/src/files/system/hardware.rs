use core::fmt::{self, Write};

use super::window::Window;
use crate::bindings::{nvgpu_drm_ok, nvgpu_pci_bdf, nvgpu_pci_cfg, virtio_gpu_has_3d};
use crate::cpu;

pub const GRAPHICS_NODE: &[u8] = b"renderD128";
const GRAPHICS_NUMBER: u64 = 226 << 8 | 128;
const DEVICE: &[u8] = b"/sys/dev/char/226:128/device/";
const ONLINE: [&[u8]; 3] =
    [b"/sys/devices/system/cpu/online", b"/sys/devices/system/cpu/possible", b"/sys/devices/system/cpu/present"];

const DIRECTORIES: [&[u8]; 3] = [b"/sys", b"/sys/kernel", b"/sys/devices"];
const GRAPHICS_DIRECTORIES: [&[u8]; 7] = [
    b"/sys/dev",
    b"/sys/dev/char",
    b"/sys/dev/char/226:128",
    b"/sys/dev/char/226:128/device",
    b"/sys/dev/char/226:128/device/drm",
    b"/sys/bus",
    b"/sys/bus/pci",
];

const SETTINGS: [(&[u8], &str); 9] = [
    (b"/proc/sys/vm/overcommit_memory", "0\n"),
    (b"/proc/sys/vm/overcommit_ratio", "50\n"),
    (b"/proc/sys/vm/mmap_min_addr", "65536\n"),
    (b"/proc/sys/vm/max_map_count", "65530\n"),
    (b"/proc/sys/kernel/pid_max", "32768\n"),
    (b"/proc/sys/kernel/osrelease", "6.1.0-osdev\n"),
    (b"/proc/sys/fs/pipe-max-size", "1048576\n"),
    (b"/sys/kernel/mm/transparent_hugepage/enabled", "always madvise [never]\n"),
    (b"/sys/kernel/mm/transparent_hugepage/defrag", "always defer madvise [never]\n"),
];

const VIRTIO_EVENT: &str = "DRIVER=virtio_gpu\nPCI_CLASS=38000\nPCI_ID=1AF4:1050\nPCI_SUBSYS_ID=1AF4:1100\n\
    PCI_SLOT_NAME=0000:00:1c.0\nMODALIAS=pci:v00001AF4d00001050sv00001AF4sd00001100bc03sc80i00\n";
pub const FILES: [&[u8]; 6] = [b"uevent", b"vendor", b"device", b"revision", b"subsystem_vendor", b"subsystem_device"];

#[derive(Clone, Copy)]
pub struct Card {
    pub is_virtio: bool,
    pub ids: u32,
    pub subsystem: u32,
    pub class: u32,
    pub place: (u32, u32, u32),
}

pub const VIRTIO: Card = Card { is_virtio: true, ids: 0x1050_1AF4, subsystem: 0x1100_1AF4, class: 0, place: (0, 0, 0) };

fn card() -> Option<Card> {
    // SAFETY: these only read what the drivers found out when they started.
    unsafe {
        if virtio_gpu_has_3d() != 0 {
            return Some(VIRTIO);
        }
        if nvgpu_drm_ok() == 0 {
            return None;
        }
        let mut place = (0, 0, 0);
        nvgpu_pci_bdf(&raw mut place.0, &raw mut place.1, &raw mut place.2);
        let [ids, class, subsystem] = [0x00, 0x08, 0x2C].map(|register| nvgpu_pci_cfg(register));
        Some(Card { is_virtio: false, ids, subsystem, class, place })
    }
}

pub fn has_graphics() -> bool {
    card().is_some()
}

pub fn device_number(name: &[u8]) -> Option<u64> {
    (name == b"dri/renderD128" && has_graphics()).then_some(GRAPHICS_NUMBER)
}

pub fn is_directory(path: &[u8]) -> bool {
    DIRECTORIES.contains(&path) || GRAPHICS_DIRECTORIES.contains(&path) && has_graphics()
}

pub fn link(path: &[u8]) -> Option<&'static [u8]> {
    (path.strip_prefix(DEVICE) == Some(b"subsystem") && has_graphics()).then_some(b"/sys/bus/pci")
}

pub fn has(path: &[u8]) -> bool {
    ONLINE.contains(&path)
        || SETTINGS.iter().any(|(known, _)| *known == path)
        || path.strip_prefix(DEVICE).is_some_and(|file| FILES.contains(&file)) && has_graphics()
}

pub fn card_file(out: &mut impl Write, card: Card, file: &[u8]) -> fmt::Result {
    let Card { is_virtio, ids, subsystem, class, place: (bus, slot, function) } = card;
    let [(vendor, device), (own_vendor, own_device)] = [ids, subsystem].map(|ids| (ids as u16, ids >> 16));
    match file {
        b"uevent" if is_virtio => out.write_str(VIRTIO_EVENT),
        b"uevent" => {
            writeln!(out, "DRIVER=nouveau\nPCI_CLASS={:05X}\nPCI_ID={vendor:04X}:{device:04X}", class >> 8 & 0xF_FFFF)?;
            writeln!(out, "PCI_SUBSYS_ID={own_vendor:04X}:{own_device:04X}")?;
            writeln!(out, "PCI_SLOT_NAME=0000:{bus:02x}:{slot:02x}.{function:x}")
        }
        b"vendor" => writeln!(out, "0x{vendor:04x}"),
        b"device" => writeln!(out, "0x{device:04x}"),
        b"revision" => writeln!(out, "0x{:02x}", class as u8),
        b"subsystem_vendor" => writeln!(out, "0x{own_vendor:04x}"),
        _ => writeln!(out, "0x{own_device:04x}"),
    }
}

pub fn print(path: &[u8], out: &mut Window) -> fmt::Result {
    if let Some((_, text)) = SETTINGS.iter().find(|(known, _)| *known == path) {
        return out.write_str(text);
    }
    if let (Some(file), Some(card)) = (path.strip_prefix(DEVICE), card()) {
        return card_file(out, card, file);
    }
    match cpu::count() {
        1 => writeln!(out, "0"),
        count => writeln!(out, "0-{}", count - 1),
    }
}
