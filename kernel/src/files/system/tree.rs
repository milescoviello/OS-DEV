use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::hardware::{Card, card_file};
use super::window::Window;
use super::{class, disks, networks, processors, usb};
use crate::{acpi, pci};

const DEEPEST: usize = 8;
const PCI_FILES: [&str; 11] = [
    "class",
    "config",
    "device",
    "irq",
    "modalias",
    "resource",
    "revision",
    "subsystem_device",
    "subsystem_vendor",
    "uevent",
    "vendor",
];

#[derive(Clone, PartialEq, Eq)]
pub enum Kind {
    Directory,
    File,
    Setting,
    Link(String),
}

pub struct Item {
    pub name: String,
    pub kind: Kind,
}

struct Parts<'a> {
    names: [&'a str; DEEPEST],
    count: usize,
}

impl<'a> Parts<'a> {
    fn of(path: &'a [u8]) -> Option<Self> {
        let path = str::from_utf8(path.strip_prefix(b"/sys")?).ok()?;
        let mut parts = Self { names: [""; DEEPEST], count: 0 };
        for name in path.split('/').filter(|name| !matches!(*name, "" | ".")) {
            if name == ".." {
                parts.count = parts.count.saturating_sub(1);
                continue;
            }
            *parts.names.get_mut(parts.count)? = name;
            parts.count += 1;
        }
        Some(parts)
    }

    fn names(&self) -> &[&'a str] {
        &self.names[..self.count]
    }
}

pub fn items(kind: &Kind, names: impl IntoIterator<Item = impl Into<String>>) -> Vec<Item> {
    names.into_iter().map(|name| Item { name: name.into(), kind: kind.clone() }).collect()
}

fn pci_devices() -> impl Iterator<Item = (String, &'static pci::Found)> {
    let name = |found: &pci::Found| format!("0000:{:02x}:{:02x}.{:x}", found.bus, found.slot, found.func);
    pci::found().iter().map(move |found| (name(found), found))
}

fn pci_device(name: &str) -> Option<&'static pci::Found> {
    pci_devices().find(|(known, _)| known == name).map(|(_, found)| found)
}

fn inside(directory: &[&str]) -> Option<Vec<Item>> {
    let directories = |names: &[&str]| items(&Kind::Directory, names.iter().copied());
    Some(match directory {
        [] => directories(&["block", "bus", "class", "dev", "devices", "firmware", "kernel"]),
        ["block", rest @ ..] => disks::inside(rest)?,
        ["dev"] => directories(&["block", "char"]),
        ["dev", "block"] => disks::by_number(),
        ["dev", "char"] => class::by_number(),
        ["devices"] => directories(&["pci0000:00", "system"]),
        ["devices", "system"] => directories(&["cpu"]),
        ["devices", "system", "cpu", rest @ ..] => processors::inside(rest)?,
        ["class", "block"] => disks::by_name(),
        ["class", "net", rest @ ..] => networks::inside(rest)?,
        ["class", rest @ ..] => class::inside(rest)?,
        ["firmware"] => directories(&["acpi"]),
        ["firmware", "acpi"] => directories(&["tables"]),
        ["firmware", "acpi", "tables"] => items(&Kind::File, acpi::tables().map(|(name, _)| name)),
        ["bus"] => directories(&["pci", "usb"]),
        ["bus", "usb"] => directories(&["devices"]),
        ["bus", "usb", "devices"] => usb::links(),
        ["devices", "pci0000:00"] => directories(&["usb1"]),
        ["devices", "pci0000:00", "usb1", rest @ ..] => usb::inside(rest)?,
        ["bus", "pci"] => directories(&["devices"]),
        ["bus", "pci", "devices"] => items(&Kind::Directory, pci_devices().map(|(name, _)| name)),
        ["bus", "pci", "devices", name] => {
            pci_device(name)?;
            items(&Kind::File, PCI_FILES)
        }
        _ => return None,
    })
}

fn print_resources(out: &mut Window, found: &pci::Found) -> fmt::Result {
    const RESOURCES: usize = 13;
    const IS_MEMORY: u64 = 0x200;
    (0..RESOURCES).try_for_each(|bar| {
        let bits = found.memory_size_bits.get(bar).copied().filter(|&bits| bits != 0);
        let range = bits.and_then(|bits| Some((pci::of(found).memory_64(bar as u8)?, (1 << bits) - 1)));
        let (start, end, flags) = range.map_or((0, 0, 0), |(start, last)| (start, start + last, IS_MEMORY));
        writeln!(out, "0x{start:016x} 0x{end:016x} 0x{flags:016x}")
    })
}

fn print_pci(out: &mut Window, found: &pci::Found, file: &str) -> fmt::Result {
    let device = pci::of(found);
    let words = [0x00, 0x08, 0x2C].map(|register| device.read(register));
    let [ids, class, subsystem] = words;
    match file {
        "config" => (0..=0xFC).step_by(4).try_for_each(|at| out.add(&device.read(at).to_le_bytes())),
        "class" => writeln!(out, "0x{:06x}", class >> 8),
        "irq" => writeln!(out, "{}", device.interrupt_line()),
        "resource" => print_resources(out, found),
        "modalias" => {
            let [_, interface, subclass, class] = class.to_le_bytes();
            write!(out, "pci:v{:08X}d{:08X}", ids as u16, ids >> 16)?;
            write!(out, "sv{:08X}sd{:08X}", subsystem as u16, subsystem >> 16)?;
            writeln!(out, "bc{class:02X}sc{subclass:02X}i{interface:02X}")
        }
        _ => {
            let card = Card { is_virtio: false, ids, subsystem, class, place: device.place(), driver: None };
            card_file(out, card, file.as_bytes())
        }
    }
}

fn without_links(path: &[u8]) -> Option<String> {
    let parts = Parts::of(path)?;
    let mut done: Vec<&str> = Vec::new();
    for (index, name) in parts.names().iter().enumerate() {
        let is_last = index + 1 == parts.count;
        let item = if is_last { None } else { inside(&done)?.into_iter().find(|item| item.name == *name) };
        if let Some(Item { kind: Kind::Link(target), .. }) = item {
            let mut whole: Vec<&str> = done.clone();
            for part in target.split('/') {
                if part == ".." { _ = whole.pop() } else { whole.push(part) }
            }
            whole.extend(&parts.names()[index + 1..]);
            return Some(format!("/sys/{}", whole.join("/")));
        }
        done.push(name);
    }
    Some(format!("/sys/{}", parts.names().join("/")))
}

pub fn behind_link(path: &[u8]) -> Option<String> {
    let path = without_links(path)?;
    match find_there(&path)? {
        Kind::Link(target) => without_links(format!("{path}/../{target}").as_bytes()),
        _ => Some(path),
    }
}

pub fn list(path: &[u8]) -> Option<Vec<Item>> {
    inside(Parts::of(behind_link(path)?.as_bytes())?.names())
}

pub fn find(path: &[u8]) -> Option<Kind> {
    find_there(&without_links(path)?)
}

fn find_there(path: &str) -> Option<Kind> {
    let parts = Parts::of(path.as_bytes())?;
    let Some((name, directory)) = parts.names().split_last() else { return Some(Kind::Directory) };
    inside(directory)?.iter().find(|item| item.name == *name).map(|item| item.kind.clone())
}

pub fn print(path: &[u8], out: &mut Window) -> fmt::Result {
    let path = without_links(path).ok_or(fmt::Error)?;
    let parts = Parts::of(path.as_bytes()).ok_or(fmt::Error)?;
    match parts.names() {
        ["firmware", "acpi", "tables", name] => {
            let (_, table) = acpi::tables().find(|(known, _)| known == name).ok_or(fmt::Error)?;
            out.add(table)
        }
        ["block", rest @ ..] => disks::print(out, rest),
        ["devices", "system", "cpu", rest @ ..] => processors::print(out, rest),
        ["devices", "pci0000:00", "usb1", rest @ ..] => usb::print(out, rest),
        ["class", "net", rest @ ..] => networks::print(out, rest),
        ["class", rest @ ..] => class::print(out, rest),
        ["bus", "pci", "devices", name, file] => print_pci(out, pci_device(name).ok_or(fmt::Error)?, file),
        _ => Err(fmt::Error),
    }
}

/// A shell that redirects into a setting empties it first.
pub fn write(path: &[u8], data: &[u8]) -> Option<()> {
    if data.is_empty() {
        return (find(path)? == Kind::Setting).then_some(());
    }
    let parts = Parts::of(path)?;
    let ["class", rest @ ..] = parts.names() else { return None };
    class::write(rest, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_there_when_its_directory_lists_it() {
        assert!(find(b"/sys") == Some(Kind::Directory));
        assert!(find(b"/sys/bus/pci/") == Some(Kind::Directory) && find(b"/sys/bus/nothing").is_none());
        assert!(find(b"/sys/a/b/c/d/e/f/g").is_none() && find(b"/proc").is_none());
        let names: Vec<String> = list(b"/sys/firmware").unwrap().into_iter().map(|item| item.name).collect();
        assert_eq!(names, ["acpi"]);
    }
}
