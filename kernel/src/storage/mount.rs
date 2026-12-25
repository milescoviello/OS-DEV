mod ext2;

use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_long, c_ulong, c_void};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicUsize, Ordering::*};

use capi::export;
use capi::memory::{slice_mut, text};
use disk::ext2::{Error, Volume};
use disk::{Disk, SECTOR, fat, iso};
pub use ext2::Files;

use super::list::volume_starts;
use super::{Device, cache, devices, find_all_once};
use crate::bindings::fatvol_dirent;
use crate::lock::TaskLock;
use crate::log;
use crate::once::Once;

const MOST_MOUNTS: usize = 8;
const SMALLEST_IMAGE: u64 = 1024;
const MOST_LISTED: usize = 32;

struct Memory {
    start: *mut u8,
    sectors: u64,
}

// SAFETY: whoever mounted the memory gave it away, and it stays allocated.
unsafe impl Send for Memory {}
// SAFETY: as above. The file systems keep their own changes apart.
unsafe impl Sync for Memory {}

#[derive(Clone, Copy)]
enum Source {
    Device(&'static Device),
    Memory(&'static Memory),
}

enum FileSystem {
    Fat,
    Ext2(Volume<Source>),
    Iso9660,
}

struct Mount {
    index: usize,
    source: Source,
    start: u64,
    file_system: FileSystem,
}

static MOUNTS: [Once<Mount>; MOST_MOUNTS] = [const { Once::new() }; MOST_MOUNTS];
static COUNT: AtomicUsize = AtomicUsize::new(0);
static ADDING: TaskLock<()> = TaskLock::new(());

impl Memory {
    fn at(&self, first: u64, len: usize) -> Option<*mut u8> {
        let end = first.checked_add((len / SECTOR) as u64)?;
        (end <= self.sectors).then(|| self.start.wrapping_add(first as usize * SECTOR))
    }
}

impl Disk for Source {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        match self {
            Self::Device(device) => device.read(first, out),
            Self::Memory(memory) => {
                // SAFETY: `at` checked that the memory holds these sectors.
                unsafe { memory.at(first, out.len())?.copy_to_nonoverlapping(out.as_mut_ptr(), out.len()) };
                Some(())
            }
        }
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        match self {
            Self::Device(device) => device.write(first, data),
            Self::Memory(memory) => {
                // SAFETY: as in `read`.
                unsafe { memory.at(first, data.len())?.copy_from_nonoverlapping(data.as_ptr(), data.len()) };
                Some(())
            }
        }
    }

    fn read_again(&self, first: u64, out: &mut [u8]) -> Option<()> {
        match self {
            Self::Device(device) => device.read_again(first, out),
            Self::Memory(_) => self.read(first, out),
        }
    }
}

/// What is not recognised counts as an empty FAT volume, so the numbers of the disks after it stay the same.
fn file_system_on(source: Source, start: u64) -> FileSystem {
    match Volume::open(source, start) {
        Ok(volume) => return FileSystem::Ext2(volume),
        Err(Error::Unsupported) => log!("[mount] the ext2 volume at LBA {start} has features that the driver lacks"),
        Err(_) => {}
    }
    if iso::Volume::open(source, start).is_some() { FileSystem::Iso9660 } else { FileSystem::Fat }
}

fn add(source: Source, start: u64) -> Option<&'static Mount> {
    let _turn = ADDING.lock();
    let index = COUNT.load(Relaxed);
    let mount = MOUNTS.get(index)?.get(|| Mount { index, source, start, file_system: file_system_on(source, start) });
    COUNT.store(index + 1, Release);
    Some(mount)
}

impl FileSystem {
    fn name(&self) -> &'static str {
        match self {
            Self::Fat => "fat",
            Self::Ext2(_) => "ext2",
            Self::Iso9660 => "iso9660",
        }
    }
}

fn mount_devices() {
    find_all_once();
    for device in devices() {
        let is_first_missing = volume_starts(device).all(|start| start != 0);
        for start in volume_starts(device).chain(is_first_missing.then_some(0)) {
            let Some(mount) = add(Source::Device(device), start) else { continue };
            let (number, name, kind) = (mount.index + 1, device.name(), mount.file_system.name());
            log!("[mount] disk{number} = blockdev {} ({name}) at LBA {start}, fstype {kind}", device.index);
        }
    }
}

fn mounts() -> impl Iterator<Item = &'static Mount> {
    static IS_SCANNED: Once<()> = Once::new();
    IS_SCANNED.get(mount_devices);
    MOUNTS.iter().take(COUNT.load(Acquire)).filter_map(Once::done)
}

fn mount(index: c_int) -> Option<&'static Mount> {
    mounts().nth(usize::try_from(index).ok()?)
}

fn fill(place: &mut fatvol_dirent, name: &[u8], is_directory: bool, size: u32) {
    let last = place.name.len() - 1;
    place.name.fill(0);
    place.name[..last].iter_mut().zip(name).for_each(|(to, byte)| *to = byte.cast_signed());
    place.is_dir = is_directory.into();
    place.size = if is_directory { 0 } else { size };
}

impl Mount {
    fn fat(&self) -> Option<fat::Volume<Source>> {
        fat::Volume::open(self.source, self.start)
    }

    fn iso(&self) -> Option<iso::Volume<Source>> {
        iso::Volume::open(self.source, self.start)
    }

    fn list(&'static self, path: &[u8], out: &mut [fatvol_dirent]) -> c_int {
        match self.file_system {
            FileSystem::Ext2(_) => {
                Files::of(self).and_then(|files| files.list(path, out)).map_or(-1, |count| count as c_int)
            }
            FileSystem::Iso9660 => self.list_iso(path, out),
            FileSystem::Fat => self.list_fat(path, out),
        }
    }

    fn list_iso(&self, path: &[u8], out: &mut [fatvol_dirent]) -> c_int {
        let mut places = out.iter_mut();
        let mut count = 0;
        let listed = self.iso().and_then(|volume| {
            volume.list(path, |name, found| {
                let Some(place) = places.next() else { return false };
                fill(place, name, found.is_directory, found.size);
                count += 1;
                true
            })
        });
        if listed.is_some() { count } else { -1 }
    }

    fn list_fat(&self, path: &[u8], out: &mut [fatvol_dirent]) -> c_int {
        let (Some(volume), mut places) = (self.fat(), out.iter_mut()) else { return 0 };
        let mut count = 0;
        volume.list(path, |entry| {
            let Some(place) = places.next() else { return false };
            fill(place, entry.name().bytes(), entry.is_directory(), entry.size());
            count += 1;
            true
        });
        count
    }

    fn read(&'static self, path: &[u8], offset: u64, out: &mut [u8]) -> Option<usize> {
        match self.file_system {
            FileSystem::Ext2(_) => Files::of(self)?.read(path, offset, out),
            FileSystem::Iso9660 => self.iso()?.read(path, offset, out),
            FileSystem::Fat => self.fat()?.read(path, offset, out),
        }
    }

    fn find(&self, path: &[u8]) -> Option<(u32, bool)> {
        if self.is_fat() {
            self.fat()?.find(path).map(|found| (found.size, found.is_directory))
        } else {
            self.iso()?.find(path).map(|found| (found.size, found.is_directory))
        }
    }

    fn is_fat(&self) -> bool {
        matches!(self.file_system, FileSystem::Fat)
    }
}

pub fn first_ext2_volume() -> Option<Files> {
    mounts().find_map(Files::of)
}

pub fn log_other_volumes(mut show: impl FnMut(&[u8], Option<u64>)) -> usize {
    let mut count = 0;
    for mount in mounts().filter(|mount| !mount.is_fat()) {
        let is_ext2 = matches!(mount.file_system, FileSystem::Ext2(_));
        let (kind, access) = if is_ext2 { ("ext2", "read-write") } else { ("ISO 9660", "read-only") };
        let mut entries: Vec<fatvol_dirent> = Vec::new();
        if entries.try_reserve_exact(MOST_LISTED).is_err() {
            break;
        }
        entries.resize(MOST_LISTED, fatvol_dirent { name: [0; 256], size: 0, is_dir: 0 });
        let len = mount.list(b"", &mut entries).max(0) as usize;
        let noun = if len == 1 { "entry" } else { "entries" };
        log!("    {kind} volume mounted ({access}) as /disk{}: {len} root {noun}", mount.index + 1);
        for entry in &entries[..len] {
            // SAFETY: the file systems end each name with a zero.
            let name = unsafe { CStr::from_ptr(entry.name.as_ptr()) }.to_bytes();
            show(name, (entry.is_dir == 0).then_some(entry.size.into()));
        }
        count += 1;
    }
    count
}

pub fn print_all(out: &mut impl Write) -> fmt::Result {
    if mounts().next().is_none() {
        return writeln!(out, "no FAT32 disk volumes found");
    }
    for (number, mount) in (1..).zip(mounts()) {
        let name = if let Source::Device(device) = mount.source { device.name() } else { "memory" };
        writeln!(out, "  /disk{number}  on {name} @ LBA {}  (read-only)", mount.start)?;
    }
    Ok(())
}

fn index_of(name: &[u8]) -> Option<usize> {
    let index = match name.strip_prefix(b"disk")? {
        &[digit @ b'1'..=b'9'] => usize::from(digit - b'1'),
        _ => return None,
    };
    (index < mounts().count()).then_some(index)
}

fn mount_memory(start: *mut u8, len: u64) -> Option<usize> {
    static MEMORY: [Once<Memory>; MOST_MOUNTS] = [const { Once::new() }; MOST_MOUNTS];
    if start.is_null() || len < SMALLEST_IMAGE {
        return None;
    }
    let mounted = mounts().count();
    let place = MEMORY.iter().skip(mounted).find(|place| place.done().is_none())?;
    add(Source::Memory(place.get(|| Memory { start, sectors: len / SECTOR as u64 })), 0).map(|mount| mount.index)
}

export! {
    fn blockdev_mount_count() -> c_int { mounts().count() as c_int }
    fn blockdev_drop_mount_caches(index: c_int) {
        if let Some(Mount { source: Source::Device(device), .. }) = mount(index) {
            cache::forget_owner(device.cache_owner());
        }
    }
    fn blockdev_losetup(start: *mut u8, len: u64) -> c_int { mount_memory(start, len).map_or(-1, |index| index as c_int) }
}

export! {
    unsafe fn blockdev_mount_index(name: *const c_char) -> c_int {
        index_of(text(name)).map_or(-1, |index| index as c_int)
    }
    unsafe fn blockdev_mount_list(index: c_int, path: *const c_char, out: *mut fatvol_dirent, most: c_int) -> c_int {
        let (Some(mount), Ok(most @ 1..)) = (mount(index), usize::try_from(most)) else { return 0 };
        mount.list(text(path), core::slice::from_raw_parts_mut(out, most))
    }
    unsafe fn blockdev_mount_read(index: c_int, path: *const c_char, out: *mut c_void, room: c_ulong) -> c_long {
        blockdev_mount_pread(index, path, out, room, 0)
    }
    unsafe fn blockdev_mount_pread(
        index: c_int, path: *const c_char, out: *mut c_void, room: c_ulong, offset: c_ulong,
    ) -> c_long {
        let out = slice_mut(out.cast(), room as usize);
        mount(index).and_then(|mount| mount.read(text(path), offset, out)).map_or(-1, |len| len as c_long)
    }
    unsafe fn blockdev_mount_isdir(index: c_int, path: *const c_char) -> c_int {
        let (Some(mount), path) = (mount(index), text(path)) else { return 0 };
        let is_directory = match Files::of(mount) {
            Some(files) => files.find(path).map(|node| node.inode.is_directory()),
            None => mount.find(path).map(|(_, is_directory)| is_directory),
        };
        is_directory.map_or(if mount.is_fat() { 0 } else { -1 }, c_int::from)
    }
    unsafe fn blockdev_mount_stat(
        index: c_int, path: *const c_char, size: *mut u32, is_directory: *mut c_int, inode: *mut u32, modified: *mut u32,
        links: *mut u32, mode: *mut u32,
    ) -> c_int {
        let (Some(mount), path) = (mount(index), text(path)) else { return -1 };
        let is_there = if let Some(files) = Files::of(mount) {
            let Some(node) = files.find(path) else { return -1 };
            ext2::show(&node, size, inode, modified, links, mode);
            node.inode.is_directory()
        } else {
            [inode, modified, links, mode].into_iter().filter_map(|unknown| unknown.as_mut()).for_each(|unknown| *unknown = 0);
            let Some((bytes, is_there)) = mount.find(path) else { return -1 };
            if let Some(size) = size.as_mut() {
                *size = bytes;
            }
            is_there
        };
        if let Some(to) = is_directory.as_mut() {
            *to = is_there.into();
        }
        0
    }
}
