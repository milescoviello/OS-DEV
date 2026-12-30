use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::tree::{Item, Kind, items};
use super::window::Window;
use crate::linux_calls::as_seen;
use crate::storage::loops;
use crate::storage::names::{self, MOST_PARTITIONS, Named, Part};

const FILES: [&str; 8] = ["dev", "ext_range", "hidden", "range", "removable", "ro", "size", "uevent"];
const PART_FILES: [&str; 6] = ["dev", "partition", "ro", "size", "start", "uevent"];
const QUEUE: [&str; 8] = [
    "discard_granularity",
    "discard_max_bytes",
    "logical_block_size",
    "minimum_io_size",
    "nr_requests",
    "optimal_io_size",
    "physical_block_size",
    "rotational",
];
const DEVICE: [&str; 3] = ["model", "type", "vendor"];
const IMAGE: [&str; 6] = ["autoclear", "backing_file", "dio", "offset", "partscan", "sizelimit"];

fn disk(name: &str) -> Option<Named> {
    names::all().into_iter().find(|disk| disk.name == name)
}

fn part<'a>(disk: &'a Named, name: &str) -> Option<&'a Part> {
    disk.parts.iter().find(|part| part.name == name)
}

pub fn inside(directory: &[&str]) -> Option<Vec<Item>> {
    Some(match directory {
        [] => items(&Kind::Directory, names::all().into_iter().map(|disk| disk.name)),
        [name] => {
            let disk = disk(name)?;
            let mut inside = items(&Kind::File, FILES);
            inside.extend(items(&Kind::Directory, ["device", "holders", "queue", "slaves"]));
            inside.extend(items(&Kind::Directory, disk.image().map(|_| "loop")));
            inside.extend(items(&Kind::Directory, disk.parts.into_iter().map(|part| part.name)));
            inside.push(subsystem("../../class/block"));
            inside
        }
        [name, directory] => {
            let disk = disk(name)?;
            match *directory {
                "queue" => items(&Kind::File, QUEUE),
                "device" => items(&Kind::File, DEVICE),
                "loop" => items(&Kind::File, disk.image().map(|_| IMAGE)?),
                "holders" | "slaves" => Vec::new(),
                other => {
                    part(&disk, other)?;
                    let mut inside = items(&Kind::File, PART_FILES);
                    inside.extend(items(&Kind::Directory, ["holders"]));
                    inside.push(subsystem("../../../class/block"));
                    inside
                }
            }
        }
        [_, _, "holders"] => Vec::new(),
        _ => return None,
    })
}

fn subsystem(path: &str) -> Item {
    Item { name: "subsystem".into(), kind: Kind::Link(path.into()) }
}

pub fn by_name() -> Vec<Item> {
    let mut links = Vec::new();
    let mut add = |name: String, path: String| {
        links.push(Item { name, kind: Kind::Link(format!("../../block/{path}")) });
    };
    for disk in names::all() {
        add(disk.name.clone(), disk.name.clone());
        disk.parts.iter().for_each(|part| add(part.name.clone(), format!("{}/{}", disk.name, part.name)));
    }
    links
}

pub fn by_number() -> Vec<Item> {
    let mut links = Vec::new();
    let mut add = |(major, minor): (u32, u32), path: String| {
        links.push(Item { name: format!("{major}:{minor}"), kind: Kind::Link(format!("../../block/{path}")) });
    };
    for disk in names::all() {
        add(disk.number, disk.name.clone());
        disk.parts.iter().for_each(|part| add(part.number, format!("{}/{}", disk.name, part.name)));
    }
    links
}

pub fn print(out: &mut Window, parts: &[&str]) -> fmt::Result {
    let disk = parts.first().and_then(|name| disk(name)).ok_or(fmt::Error)?;
    let read_only = u8::from(!disk.can_write);
    let print_number = |out: &mut Window, (major, minor)| writeln!(out, "{major}:{minor}");
    let print_event = |out: &mut Window, (major, minor), name: &str, kind| {
        writeln!(out, "MAJOR={major}\nMINOR={minor}\nDEVNAME={name}\nDEVTYPE={kind}")
    };
    match parts[1..] {
        ["dev"] => print_number(out, disk.number),
        ["size"] => writeln!(out, "{}", disk.sectors),
        ["ro"] => writeln!(out, "{read_only}"),
        ["removable"] => writeln!(out, "{}", u8::from(disk.is_removable)),
        ["hidden"] => writeln!(out, "0"),
        ["ext_range" | "range"] => writeln!(out, "{}", MOST_PARTITIONS + 1),
        ["uevent"] => print_event(out, disk.number, &disk.name, "disk"),
        ["queue", "logical_block_size" | "physical_block_size" | "minimum_io_size"] => writeln!(out, "512"),
        ["queue", "nr_requests"] => writeln!(out, "1"),
        ["queue", _] => writeln!(out, "0"),
        ["loop", file] => {
            let number = disk.image().ok_or(fmt::Error)?;
            let setup = loops::setup(number).ok_or(fmt::Error)?;
            match file {
                "autoclear" => writeln!(out, "{}", u8::from(setup.ends_with_mount)),
                "backing_file" => {
                    out.add(as_seen(&loops::file_name(number).ok_or(fmt::Error)?))?;
                    writeln!(out)
                }
                "offset" => writeln!(out, "{}", setup.offset),
                "partscan" => writeln!(out, "{}", u8::from(setup.shows_parts)),
                "sizelimit" => writeln!(out, "{}", setup.limit),
                _ => writeln!(out, "0"),
            }
        }
        ["device", "type"] => writeln!(out, "0"),
        ["device", "vendor"] => writeln!(out, "OS-DEV"),
        ["device", _] => writeln!(out, "{}", disk.model),
        [name, file] => {
            let part = part(&disk, name).ok_or(fmt::Error)?;
            match file {
                "dev" => print_number(out, part.number),
                "partition" => writeln!(out, "{}", part.index),
                "ro" => writeln!(out, "{read_only}"),
                "size" => writeln!(out, "{}", part.sectors),
                "start" => writeln!(out, "{}", part.start),
                _ => print_event(out, part.number, &part.name, "partition"),
            }
        }
        _ => Err(fmt::Error),
    }
}
