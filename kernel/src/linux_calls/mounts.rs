use alloc::vec::Vec;
use core::ffi::c_int;

use super::errors::*;
use super::permissions::check_can;
use super::status::Status;
use super::{Arguments, calls, loops, paths};
use crate::files::binds::{self, Rules};
use crate::files::{Path, open_path};
use crate::memory::frames;
use crate::processes::capabilities::Capability::Administer;
use crate::storage::mount::volatile;
use crate::storage::{self, blocks, mount as volumes};

const READ_ONLY: u64 = 1;
const IGNORES_SET_IDS: u64 = 2;
const HAS_NO_DEVICES: u64 = 4;
const RUNS_NOTHING: u64 = 8;
const CHANGES_FLAGS: u64 = 32;
const SHOWS_DIRECTORY: u64 = 4096;
const MOVES: u64 = 8192;
/// How a mount is shared with other namespaces. Here each has a copy of its own, which is what `private` means.
const PRIVATE: u64 = 1 << 18;
const OTHER_WAYS_TO_SHARE: u64 = 1 << 17 | 1 << 19 | 1 << 20;

const KINDS: [(&[u8], &str); 7] = [
    (b"vfat", "fat"),
    (b"msdos", "fat"),
    (b"ext2", "ext2"),
    (b"ext3", "ext2"),
    (b"ext4", "ext2"),
    (b"iso9660", "iso9660"),
    (b"auto", ""),
];

fn rules_from(flags: u64) -> Rules {
    let has = |flag| flags & flag != 0;
    Rules {
        is_read_only: has(READ_ONLY),
        ignores_set_ids: has(IGNORES_SET_IDS),
        has_no_devices: has(HAS_NO_DEVICES),
        runs_nothing: has(RUNS_NOTHING),
    }
}

pub fn flags_of(rules: Rules) -> u64 {
    let flag = |is_set, flag| if is_set { flag } else { 0 };
    flag(rules.is_read_only, READ_ONLY)
        | flag(rules.ignores_set_ids, IGNORES_SET_IDS)
        | flag(rules.has_no_devices, HAS_NO_DEVICES)
        | flag(rules.runs_nothing, RUNS_NOTHING)
}

fn existing(a: &Arguments, at: usize) -> Result<Path, Errno> {
    let path = paths::without_links(a.path(at)?)?;
    Status::of_path(path.bytes(), true)?;
    Ok(path)
}

fn volume_on(a: &Arguments, target: &Path, is_read_only: bool) -> Result<(Path, &'static str), Errno> {
    if !Status::of_path(target.bytes(), true)?.is_directory() {
        return Err(ENOTDIR);
    }
    let source = a.path(0)?;
    let region = source.bytes().strip_prefix(b"/dev/").and_then(blocks::find).ok_or(ENOTBLK)?;
    storage::find_new();
    let index = region.volume().ok_or(EINVAL)?;
    let volume = volumes::nth(index).ok_or(EINVAL)?;
    let kind = volume.kind();
    if a.has(2) {
        let name = a.text(2)?;
        let (_, wanted) = KINDS.iter().find(|(known, _)| *known == name).ok_or(ENODEV)?;
        if !wanted.is_empty() && *wanted != kind {
            return Err(EINVAL);
        }
    }
    if !is_read_only {
        volume.can_change().then_some(()).ok_or(EROFS)?;
        volume.start_use();
    }
    Ok((Path::new(&[alloc::format!("/disk{}", index + 1).as_bytes()]).map_err(|_| ENAMETOOLONG)?, kind))
}

struct InMemory {
    bytes: u64,
    permissions: u16,
}

impl InMemory {
    fn parse(options: &[u8]) -> Result<Self, Errno> {
        const FOR_EVERYBODY: u16 = 0o1777;
        const PERMISSIONS: u16 = 0o7777;
        let mut wanted = Self { bytes: volatile::usual_size(), permissions: FOR_EVERYBODY };
        for option in options.split(|&byte| byte == b',') {
            let text = |value| str::from_utf8(value).map_err(|_| EINVAL);
            if let Some(size) = option.strip_prefix(b"size=") {
                wanted.bytes = size_in_bytes(text(size)?).ok_or(EINVAL)?;
            } else if let Some(mode) = option.strip_prefix(b"mode=") {
                wanted.permissions = u16::from_str_radix(text(mode)?, 8).map_err(|_| EINVAL)? & PERMISSIONS;
            }
        }
        Ok(wanted)
    }
}

fn size_in_bytes(text: &str) -> Option<u64> {
    if let Some(percent) = text.strip_suffix('%') {
        return (frames::bytes_of_ram() / 100).checked_mul(percent.parse().ok()?);
    }
    let digits = text.trim_end_matches(|unit: char| unit.is_ascii_alphabetic());
    let shift = match &text[digits.len()..] {
        "" => 0,
        "k" | "K" => 10,
        "m" | "M" => 20,
        "g" | "G" => 30,
        _ => return None,
    };
    digits.parse::<u64>().ok()?.checked_mul(1 << shift)
}

fn new_in_memory(a: &Arguments) -> Result<(Path, &'static str), Errno> {
    volatile::remove_unused();
    let InMemory { bytes, permissions } = InMemory::parse(&if a.has(4) { a.text(4)? } else { Vec::new() })?;
    let volume = volatile::add(bytes, permissions).ok_or(ENOMEM)?;
    Ok((Path::new(&[alloc::format!("/disk{}", volume.index + 1).as_bytes()]).map_err(|_| ENAMETOOLONG)?, "tmpfs"))
}

fn mount(a: &Arguments) -> Result<(), Errno> {
    check_can(a.process()?, Administer)?;
    let flags = a.word(3);
    let target = existing(a, 1)?;
    if flags & (PRIVATE | OTHER_WAYS_TO_SHARE) != 0 {
        return if flags & OTHER_WAYS_TO_SHARE == 0 { Ok(()) } else { Err(EINVAL) };
    }
    if flags & MOVES != 0 {
        return Err(EINVAL);
    }
    let mut rules = rules_from(flags);
    if flags & CHANGES_FLAGS != 0 {
        return binds::set_rules(target.bytes(), rules).map_err(|_| EINVAL);
    }
    let source = if a.has(0) { a.text(0)? } else { b"none".to_vec() };
    let (from, kind) = if flags & SHOWS_DIRECTORY != 0 {
        let from = existing(a, 0)?;
        // Linux takes the flags for this only in a second call, which `CHANGES_FLAGS` belongs to.
        rules = binds::rules_of(from.bytes());
        let is_directory = |path: &Path| Status::of_path(path.bytes(), true).is_ok_and(|status| status.is_directory());
        if is_directory(&from) != is_directory(&target) {
            return Err(ENOTDIR);
        }
        (binds::resolve(from.bytes()).map_err(|_| ENAMETOOLONG)?, "none")
    } else if a.has(2) && a.text(2)? == b"tmpfs" {
        new_in_memory(a)?
    } else {
        volume_on(a, &target, rules.is_read_only)?
    };
    let shown = Path::new(&[&source]).map_err(|_| ENAMETOOLONG)?;
    binds::mount(binds::Mounted { from, to: target, source: shown, kind, rules }).map_err(|_| ENOMEM)
}

fn unmount(a: &Arguments) -> Result<(), Errno> {
    check_can(a.process()?, Administer)?;
    let target = existing(a, 0)?;
    storage::flush_all().then_some(()).ok_or(EIO)?;
    let from = binds::source_of(target.bytes()).map_err(|_| EINVAL)?;
    let volume = from.bytes().strip_prefix(b"/").and_then(volumes::by_name).map(|(volume, _)| volume);
    if volume.is_some_and(|volume| volatile::is_one(volume.index) && open_path::is_any_open(volume.index)) {
        return Err(EBUSY);
    }
    binds::unmount(target.bytes()).map_err(|_| EINVAL)?;
    if let Some(volume) = volume {
        volume.end_use_if_nobody_is_left();
        storage::flush_all().then_some(()).ok_or(EIO)?;
        volume.detach_if_wanted();
    }
    volatile::remove_unused();
    Ok(())
}

pub fn describe_disk(a: &Arguments, name: &[u8]) -> Result<c_int, Errno> {
    if name == b"loop-control" {
        return loops::control_all(a);
    }
    if let Some(result) = storage::loops::number(name).and_then(|number| loops::control(a, number)) {
        return result.map(|()| 0);
    }
    const SECTOR: i32 = 512;
    const IS_READ_ONLY: u64 = 0x125E;
    const SECTORS: u64 = 0x1260;
    const READS_PARTS_AGAIN: u64 = 0x125F;
    const FORGET_CACHED: u64 = 0x1261;
    const SECTOR_SIZE: u64 = 0x1268;
    const REAL_SECTOR_SIZE: u64 = 0x127B;
    const BLOCK_SIZE: u64 = 0x8008_1270;
    const BYTES: u64 = 0x8008_1272;
    let region = blocks::find(name).ok_or(ENXIO)?;
    match a.request() {
        BYTES => a.write(2, region.bytes()),
        SECTORS => a.write(2, region.sectors),
        SECTOR_SIZE | REAL_SECTOR_SIZE => a.write(2, SECTOR),
        BLOCK_SIZE => a.write(2, 4096i32),
        IS_READ_ONLY => a.write(2, i32::from(!region.can_be_written())),
        READS_PARTS_AGAIN if region.is_in_use() => Err(EBUSY),
        READS_PARTS_AGAIN => Ok(()),
        FORGET_CACHED => storage::flush_all().then_some(()).ok_or(EIO),
        _ => Err(ENOTTY),
    }
    .map(|()| 0)
}

fn unshare(a: &Arguments) -> Result<(), Errno> {
    const MOUNTS: u64 = 0x2_0000;
    const DIRECTORY: u64 = 0x200;
    const DESCRIPTORS: u64 = 0x400;
    let (process, flags) = (a.process()?, a.word(0));
    if flags & !(MOUNTS | DIRECTORY | DESCRIPTORS) != 0 || flags & !MOUNTS != 0 && process.has_more_threads() {
        return Err(EINVAL);
    }
    if flags & MOUNTS != 0 {
        check_can(process, Administer)?;
        binds::unshare().map_err(|_| ENOSPC)?;
    }
    Ok(())
}

calls! {
    unshare 272 |a| => unshare(a)?;
    mount 165 |a| => mount(a)?;
    umount2 166 |a| => unmount(a)?;
}
