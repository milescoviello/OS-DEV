use alloc::format;
use alloc::vec::Vec;
use core::arch::x86_64::{__cpuid, __cpuid_count};
use core::fmt::{self, Write};

use super::tree::{Item, Kind, items};
use super::window::Window;
use crate::cpu;

const TOPOLOGY: [&str; 10] = [
    "core_cpus",
    "core_cpus_list",
    "core_id",
    "core_siblings",
    "core_siblings_list",
    "package_cpus",
    "package_cpus_list",
    "physical_package_id",
    "thread_siblings",
    "thread_siblings_list",
];
const CACHE: [&str; 8] = [
    "coherency_line_size",
    "level",
    "number_of_sets",
    "shared_cpu_list",
    "shared_cpu_map",
    "size",
    "type",
    "ways_of_associativity",
];

struct Cache {
    kind: &'static str,
    level: u32,
    shared_by: u32,
    line: u32,
    ways: u32,
    sets: u32,
}

/// Every processor of a machine with this kernel is of the same kind, so the one that runs this speaks for all.
fn caches() -> Vec<Cache> {
    const CACHES: u32 = 4;
    const MOST: u32 = 8;
    if __cpuid(0).eax < CACHES {
        return Vec::new();
    }
    let answers = (0..MOST).map(|index| __cpuid_count(CACHES, index));
    answers
        .take_while(|answer| answer.eax & 0x1F != 0)
        .map(|answer| Cache {
            kind: ["", "Data", "Instruction", "Unified"][(answer.eax & 3) as usize],
            level: answer.eax >> 5 & 7,
            shared_by: (answer.eax >> 14 & 0xFFF) + 1,
            line: (answer.ebx & 0xFFF) + 1,
            ways: (answer.ebx >> 22) + 1,
            sets: answer.ecx + 1,
        })
        .collect()
}

fn threads_per_core() -> u32 {
    const TOPOLOGY: u32 = 0xB;
    if __cpuid(0).eax < TOPOLOGY { 1 } else { (__cpuid_count(TOPOLOGY, 0).ebx & 0xFFFF).max(1) }
}

fn index_of(name: &str, start: &str) -> Option<usize> {
    name.strip_prefix(start)?.parse().ok()
}

fn processor(name: &str) -> Option<usize> {
    index_of(name, "cpu").filter(|&index| index < cpu::count())
}

pub fn inside(directory: &[&str]) -> Option<Vec<Item>> {
    Some(match directory {
        [] => {
            let mut inside = items(&Kind::File, ["kernel_max", "offline", "online", "possible", "present"]);
            inside.extend(items(&Kind::Directory, (0..cpu::count()).map(|index| format!("cpu{index}"))));
            inside
        }
        [name] => {
            processor(name)?;
            items(&Kind::Directory, ["cache", "topology"])
        }
        [name, "topology"] => {
            processor(name)?;
            items(&Kind::File, TOPOLOGY)
        }
        [name, "cache"] => {
            processor(name)?;
            items(&Kind::Directory, (0..caches().len()).map(|index| format!("index{index}")))
        }
        [name, "cache", cache] => {
            processor(name)?;
            index_of(cache, "index").filter(|&index| index < caches().len())?;
            items(&Kind::File, CACHE)
        }
        _ => return None,
    })
}

fn print_group(out: &mut Window, own: usize, size: usize, is_list: bool) -> fmt::Result {
    let first = own / size * size;
    let last = (first + size).min(cpu::count()) - 1;
    match (is_list, first == last) {
        (true, true) => writeln!(out, "{first}"),
        (true, false) => writeln!(out, "{first}-{last}"),
        (false, _) => writeln!(out, "{:x}", (first..=last).fold(0u64, |bits, index| bits | 1 << index)),
    }
}

pub fn print(out: &mut Window, parts: &[&str]) -> fmt::Result {
    let count = cpu::count();
    match *parts {
        ["kernel_max"] => writeln!(out, "{}", cpu::MOST_CPUS - 1),
        ["offline"] => writeln!(out),
        [_] => print_group(out, 0, count, true),
        [name, "topology", file] => {
            let own = processor(name).ok_or(fmt::Error)?;
            let threads = threads_per_core() as usize;
            match file {
                "core_id" => writeln!(out, "{}", own / threads),
                "physical_package_id" => writeln!(out, "0"),
                "core_siblings" | "package_cpus" => print_group(out, own, count, false),
                "core_siblings_list" | "package_cpus_list" => print_group(out, own, count, true),
                other => print_group(out, own, threads, other.ends_with("_list")),
            }
        }
        [name, "cache", cache, file] => {
            let own = processor(name).ok_or(fmt::Error)?;
            let index = index_of(cache, "index").ok_or(fmt::Error)?;
            let caches = caches();
            let cache = caches.get(index).ok_or(fmt::Error)?;
            match file {
                "level" => writeln!(out, "{}", cache.level),
                "type" => writeln!(out, "{}", cache.kind),
                "size" => writeln!(out, "{}K", cache.line * cache.ways * cache.sets / 1024),
                "coherency_line_size" => writeln!(out, "{}", cache.line),
                "ways_of_associativity" => writeln!(out, "{}", cache.ways),
                "number_of_sets" => writeln!(out, "{}", cache.sets),
                other => {
                    // The answer counts the numbers that are kept free, and not the threads that are there.
                    let shared_by =
                        if cache.level < 3 { cache.shared_by.min(threads_per_core()) } else { cache.shared_by };
                    print_group(out, own, shared_by as usize, other.ends_with("_list"))
                }
            }
        }
        _ => Err(fmt::Error),
    }
}
