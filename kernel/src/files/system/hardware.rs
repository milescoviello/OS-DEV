use core::fmt::{self, Write};

use super::window::Window;
use crate::display::virtio_gpu;
use crate::usb::xhci;
use crate::{audio, camera, cpu, guests};
use crate::{intel, nvidia};

pub const GRAPHICS_NODE: &[u8] = b"renderD128";
const GRAPHICS_NUMBER: u64 = 226 << 8 | 128;
const SOUND_NUMBER: u64 = 14 << 8 | 3;
const GUESTS_NUMBER: u64 = 10 << 8 | 232;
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

pub const RELEASE_LINE: &str = "6.1.0-osdev\n";

const SETTINGS: [(&[u8], &str); 13] = [
    (b"/proc/sys/kernel/tainted", "0\n"),
    (b"/proc/sys/fs/inotify/max_queued_events", "16384\n"),
    (b"/proc/sys/fs/inotify/max_user_instances", "1024\n"),
    (b"/proc/sys/fs/inotify/max_user_watches", "65536\n"),
    (b"/proc/sys/vm/overcommit_memory", "0\n"),
    (b"/proc/sys/vm/overcommit_ratio", "50\n"),
    (b"/proc/sys/vm/mmap_min_addr", "65536\n"),
    (b"/proc/sys/vm/max_map_count", "65530\n"),
    (b"/proc/sys/kernel/pid_max", "4194304\n"),
    (b"/proc/sys/kernel/osrelease", RELEASE_LINE),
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
    pub driver: Option<&'static str>,
}

pub const VIRTIO: Card =
    Card { is_virtio: true, ids: 0x1050_1AF4, subsystem: 0x1100_1AF4, class: 0, place: (0, 0, 0), driver: None };

fn card() -> Option<Card> {
    if virtio_gpu::has_3d() {
        return Some(VIRTIO);
    }
    let (device, driver) = match nvidia::started() {
        Some(card) => (card.device, "nouveau"),
        None => (intel::device()?, "i915"),
    };
    let [ids, class, subsystem] = [0x00, 0x08, 0x2C].map(|register| device.read(register));
    Some(Card { is_virtio: false, ids, subsystem, class, place: device.place(), driver: Some(driver) })
}

pub fn has_graphics() -> bool {
    card().is_some()
}

/// The C library only starts a program in the background when `/dev/null` has the number that Linux gives it.
const MEMORY_DEVICES: u64 = 1 << 8;
const OWN_TERMINAL: u64 = 5 << 8;
const LOOP_CONTROL: u64 = 10 << 8 | 237;
const ALSA_NUMBER: u64 = 116 << 8;
const CAMERA_NUMBER: u64 = 81 << 8;
const USB_NUMBER: u64 = 189 << 8;

pub fn alsa_devices() -> impl Iterator<Item = &'static [u8]> {
    let (plays, records) = (audio::is_there(), audio::can_record());
    let all = [(&b"controlC0"[..], plays), (b"pcmC0D0p", plays), (b"pcmC0D0c", records)];
    all.into_iter().filter(|(_, is_there)| *is_there).map(|(name, _)| name)
}

/// The groups have the numbers that Debian gives them.
pub fn rights(name: &[u8]) -> (u32, u32) {
    const DISKS: u32 = 6;
    const SOUND: u32 = 29;
    const VIDEO: u32 = 44;
    match name {
        b"video0" => (0o660, VIDEO),
        b"dsp" => (0o660, SOUND),
        b"loop-control" => (0o660, DISKS),
        name if name.starts_with(b"bus/usb/") => (0o664, 0),
        name if name.starts_with(b"snd/") => (0o660, SOUND),
        _ => (0o666, 0),
    }
}

pub fn device_number(name: &[u8]) -> Option<u64> {
    match name {
        b"dri/renderD128" => has_graphics().then_some(GRAPHICS_NUMBER),
        b"dsp" => audio::is_there().then_some(SOUND_NUMBER),
        b"snd/controlC0" => audio::is_there().then_some(ALSA_NUMBER),
        b"snd/pcmC0D0p" => audio::is_there().then_some(ALSA_NUMBER + 16),
        b"snd/pcmC0D0c" => audio::can_record().then_some(ALSA_NUMBER + 24),
        b"video0" => camera::is_there().then_some(CAMERA_NUMBER),
        name if name.starts_with(b"bus/usb/001/") => {
            let number: u8 = str::from_utf8(&name[12..]).ok()?.parse().ok()?;
            xhci::numbers().contains(&number).then(|| USB_NUMBER + u64::from(number) - 1)
        }
        b"kvm" => guests::are_possible().then_some(GUESTS_NUMBER),
        b"null" => Some(MEMORY_DEVICES + 3),
        b"zero" => Some(MEMORY_DEVICES + 5),
        b"full" => Some(MEMORY_DEVICES + 7),
        b"random" => Some(MEMORY_DEVICES + 8),
        b"urandom" => Some(MEMORY_DEVICES + 9),
        b"kmsg" => Some(MEMORY_DEVICES + 11),
        b"loop-control" => Some(LOOP_CONTROL),
        b"tty" => Some(OWN_TERMINAL),
        b"ptmx" => Some(OWN_TERMINAL + 2),
        _ => None,
    }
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
    let Card { is_virtio, ids, subsystem, class, place: (bus, slot, function), driver } = card;
    let [(vendor, device), (own_vendor, own_device)] = [ids, subsystem].map(|ids| (ids as u16, ids >> 16));
    match file {
        b"uevent" if is_virtio => out.write_str(VIRTIO_EVENT),
        b"uevent" => {
            driver.map_or(Ok(()), |driver| writeln!(out, "DRIVER={driver}"))?;
            writeln!(out, "PCI_CLASS={:05X}\nPCI_ID={vendor:04X}:{device:04X}", class >> 8 & 0xF_FFFF)?;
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
