use core::sync::atomic::{AtomicU32, Ordering::*};

use crate::storage::{mount, names};

const MOST: usize = 16;
const WITHOUT_DISK: u32 = 32;
const FIRST_IN_MEMORY: u32 = 64;
const MINOR_BITS: u32 = 20;
const KEPT_IN_MEMORY: [u32; 2] = [0, 19];
const OF_DIRECTORIES: [(&[u8], u32); 4] = [(b"/dev/shm", 17), (b"/dev", 16), (b"/proc", 15), (b"/sys", 18)];

/// Every status of a file has this number, and looking for the disk of a volume makes a list of all disks.
static KNOWN: [AtomicU32; MOST] = [const { AtomicU32::new(0) }; MOST];

fn number_of_mount(index: usize) -> [u32; 2] {
    if let Some(place) = mount::volatile::place(index) {
        return [0, FIRST_IN_MEMORY + place as u32];
    }
    let Some(known) = KNOWN.get(index) else { return KEPT_IN_MEMORY };
    let mut number = known.load(Relaxed);
    if number == 0 {
        number = names::of_volume(index)
            .map_or(WITHOUT_DISK + index as u32, |(_, (major, minor))| major << MINOR_BITS | minor);
        known.store(number, Relaxed);
    }
    [number >> MINOR_BITS, number & ((1 << MINOR_BITS) - 1)]
}

fn is_below(name: &[u8], directory: &[u8]) -> bool {
    name.strip_prefix(directory).is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
}

pub fn number_of(name: &[u8]) -> [u32; 2] {
    if let Some((_, minor)) = OF_DIRECTORIES.into_iter().find(|(directory, _)| is_below(name, directory)) {
        return [0, minor];
    }
    match name.strip_prefix(b"/").and_then(mount::by_name) {
        Some((mount, _)) => number_of_mount(mount.index),
        None => KEPT_IN_MEMORY,
    }
}

pub const fn device_number([major, minor]: [u32; 2]) -> u64 {
    (major as u64) << 8 | (minor & 0xFF) as u64 | (minor as u64 >> 8) << 20
}

pub const fn major_and_minor(device: u64) -> [u32; 2] {
    [(device >> 8 & 0xFFF) as u32, (device & 0xFF | device >> 12 & !0xFF) as u32]
}

pub fn is_of_the_kernel([major, minor]: [u32; 2]) -> bool {
    major == 0 && OF_DIRECTORIES.iter().any(|&(_, own)| own == minor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_numbers_are_in_two_parts_as_on_linux() {
        let (parts, whole) = ([[8, 1], [7, 0], [259, 1040]], [0x801, 0x700, 0x41_0310]);
        assert_eq!((parts.map(device_number), whole.map(major_and_minor)), (whole, parts));
    }

    #[test]
    fn directories_of_the_kernel_are_volumes_of_their_own() {
        let numbers = [&b"/proc/1/stat"[..], b"/dev", b"/dev/shm/a", b"/sys/", b"/process", b"/tmp/a"].map(number_of);
        assert_eq!(numbers.map(|[_, minor]| minor), [15, 16, 17, 18, 19, 19]);
        assert_eq!(numbers.map(is_of_the_kernel), [true, true, true, true, false, false]);
    }
}
