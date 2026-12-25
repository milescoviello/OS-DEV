use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_long, c_ulong, c_void};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicUsize, Ordering::*};

use capi::export;
use capi::memory::text;
use disk::{Disk, SECTOR, fat, iso};

use super::list::volume_starts;
use super::{Device, cache, device, devices, find_all_once, sectors_at, status};
use crate::bindings::*;
use crate::lock::{TaskGuard, TaskLock};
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fat,
    Ext2,
    Iso9660,
}

#[derive(Clone, Copy)]
struct Mount {
    source: Source,
    start: u64,
    kind: Kind,
}

#[derive(Clone, Copy)]
struct Volume {
    read: blk_read_fn,
    write: blk_write_fn,
    context: *mut c_void,
    start: u64,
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
}

/// The C file systems tell volumes apart by this pointer: the number of a device, or the address of a `Memory`.
impl Source {
    fn context(self) -> *mut c_void {
        match self {
            Self::Device(device) => core::ptr::without_provenance_mut(device.index),
            Self::Memory(memory) => (&raw const *memory).cast_mut().cast(),
        }
    }

    unsafe fn of(context: *mut c_void) -> Option<Self> {
        if let Some(device) = c_int::try_from(context.addr()).ok().and_then(device) {
            return Some(Self::Device(device));
        }
        // SAFETY: `context` made the pointer, and it is not the number of a device.
        Some(Self::Memory(unsafe { context.cast::<Memory>().as_ref() }?))
    }

    fn volume(self, start: u64) -> Volume {
        Volume { read: Some(read_source), write: Some(write_source), context: self.context(), start }
    }
}

unsafe extern "C" fn read_source(context: *mut c_void, first: u64, count: u32, out: *mut c_void) -> c_int {
    // SAFETY: the file systems pass their context back, and a buffer for `count` sectors.
    unsafe { status(Source::of(context).and_then(|source| source.read(first, sectors_at(out, count)?))) }
}

unsafe extern "C" fn write_source(context: *mut c_void, first: u64, count: u32, data: *const c_void) -> c_int {
    // SAFETY: as in `read_source`.
    unsafe { status(Source::of(context).and_then(|source| source.write(first, sectors_at(data.cast_mut(), count)?))) }
}

/// What is not recognised counts as an empty FAT volume, so the numbers of the disks after it stay the same.
fn kind_of(source: Source, start: u64) -> Kind {
    let volume = source.volume(start);
    // SAFETY: the callbacks and the context belong together.
    unsafe {
        if ext2_probe(volume.read, volume.context, start) == 0 {
            Kind::Ext2
        } else if iso::Volume::open(source, start).is_some() {
            Kind::Iso9660
        } else {
            Kind::Fat
        }
    }
}

fn add(source: Source, start: u64) -> Option<usize> {
    let _turn = ADDING.lock();
    let index = COUNT.load(Relaxed);
    let place = MOUNTS.get(index)?;
    place.get(|| Mount { source, start, kind: kind_of(source, start) });
    COUNT.store(index + 1, Release);
    Some(index)
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Fat => "fat",
            Self::Ext2 => "ext2",
            Self::Iso9660 => "iso9660",
        }
    }
}

fn mount_devices() {
    find_all_once();
    for device in devices() {
        let is_first_missing = volume_starts(device).all(|start| start != 0);
        for start in volume_starts(device).chain(is_first_missing.then_some(0)) {
            let source = Source::Device(device);
            let Some(mount) = add(source, start).and_then(|index| MOUNTS[index].done().map(|mount| (index, mount)))
            else {
                continue;
            };
            let (index, Mount { kind, .. }) = mount;
            let (number, name, kind_name) = (index + 1, device.name(), kind.name());
            log!("[mount] disk{number} = blockdev {} ({name}) at LBA {start}, fstype {kind_name}", device.index);
            if *kind == Kind::Ext2 {
                let volume = source.volume(start);
                // SAFETY: as in `kind_of`.
                unsafe { ext2_gdt_selftest(volume.read, volume.context, start, Some(kprintf)) };
            }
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
    fn volume(&self) -> Volume {
        self.source.volume(self.start)
    }

    fn fat(&self) -> Option<fat::Volume<Source>> {
        fat::Volume::open(self.source, self.start)
    }

    fn iso(&self) -> Option<iso::Volume<Source>> {
        iso::Volume::open(self.source, self.start)
    }

    fn list(&self, path: *const c_char, out: &mut [fatvol_dirent]) -> c_int {
        let v = self.volume();
        // SAFETY: the path is a C string, and `out` has room for as many entries as it says.
        unsafe {
            match self.kind {
                Kind::Ext2 => ext2_list_path(v.read, v.context, v.start, path, out.as_mut_ptr(), out.len() as c_int),
                Kind::Iso9660 => self.list_iso(text(path), out),
                Kind::Fat => self.list_fat(text(path), out),
            }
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

    /// # Safety
    /// `path` is a C string.
    unsafe fn read(&self, path: *const c_char, out: &mut [u8]) -> c_long {
        let v = self.volume();
        let (start, room) = (out.as_mut_ptr().cast(), out.len() as c_ulong);
        // SAFETY: passed on to the caller, and `out` has `room` bytes.
        unsafe {
            match self.kind {
                Kind::Ext2 => ext2_read_path(v.read, v.context, v.start, path, start, room),
                Kind::Iso9660 => self.read_iso(text(path), 0, out),
                Kind::Fat => self.read_fat(text(path), 0, out),
            }
        }
    }

    fn read_fat(&self, path: &[u8], offset: u64, out: &mut [u8]) -> c_long {
        self.fat().and_then(|volume| volume.read(path, offset, out)).map_or(-1, |len| len as c_long)
    }

    /// # Safety
    /// As for `read`.
    unsafe fn read_at(&self, path: *const c_char, offset: u64, out: &mut [u8]) -> c_long {
        let v = self.volume();
        // SAFETY: as in `read`.
        unsafe {
            match self.kind {
                Kind::Ext2 => {
                    let (start, room) = (out.as_mut_ptr().cast(), out.len() as c_ulong);
                    ext2_pread(v.read, v.context, v.start, path, start, room, offset)
                }
                Kind::Fat => self.read_fat(text(path), offset, out),
                Kind::Iso9660 => self.read_iso(text(path), offset, out),
            }
        }
    }

    fn read_iso(&self, path: &[u8], offset: u64, out: &mut [u8]) -> c_long {
        self.iso().and_then(|volume| volume.read(path, offset, out)).map_or(-1, |len| len as c_long)
    }
}

pub fn log_other_volumes(mut show: impl FnMut(&[u8], Option<u64>)) -> usize {
    let mut count = 0;
    for (index, mount) in mounts().enumerate().filter(|(_, mount)| mount.kind != Kind::Fat) {
        let (kind, access) = if mount.kind == Kind::Ext2 { ("ext2", "read-write") } else { ("ISO 9660", "read-only") };
        let mut entries: Vec<fatvol_dirent> = Vec::new();
        if entries.try_reserve_exact(MOST_LISTED).is_err() {
            break;
        }
        entries.resize(MOST_LISTED, fatvol_dirent { name: [0; 256], size: 0, is_dir: 0 });
        let len = mount.list(c"".as_ptr(), &mut entries).max(0) as usize;
        let noun = if len == 1 { "entry" } else { "entries" };
        log!("    {kind} volume mounted ({access}) as /disk{}: {len} root {noun}", index + 1);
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

/// One change at a time. When one moved what the path cache remembers, the cache starts again before the next.
struct Change {
    epoch: c_ulong,
    _turn: TaskGuard<'static, ()>,
}

impl Change {
    fn start() -> Self {
        static TURN: TaskLock<()> = TaskLock::new(());
        let turn = TURN.lock();
        // SAFETY: only reads a counter.
        Self { epoch: unsafe { ext2_path_cache_epoch() }, _turn: turn }
    }
}

impl Drop for Change {
    fn drop(&mut self) {
        // SAFETY: the lock is still held.
        unsafe {
            if ext2_path_cache_epoch() != self.epoch {
                ext2_path_cache_flush();
            }
        }
    }
}

fn on_ext2<T>(index: c_int, or: T, run: impl FnOnce(Volume) -> T) -> T {
    mount(index).filter(|mount| mount.kind == Kind::Ext2).map_or(or, |mount| run(mount.volume()))
}

fn change_ext2(index: c_int, run: impl FnOnce(Volume) -> c_long) -> c_long {
    let _change = Change::start();
    on_ext2(index, -1, run)
}

fn mount_memory(start: *mut u8, len: u64) -> Option<usize> {
    static MEMORY: [Once<Memory>; MOST_MOUNTS] = [const { Once::new() }; MOST_MOUNTS];
    if start.is_null() || len < SMALLEST_IMAGE {
        return None;
    }
    let mounted = mounts().count();
    let place = MEMORY.iter().skip(mounted).find(|place| place.done().is_none())?;
    add(Source::Memory(place.get(|| Memory { start, sectors: len / SECTOR as u64 })), 0)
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
        mount.list(path, core::slice::from_raw_parts_mut(out, most))
    }
    unsafe fn blockdev_mount_read(index: c_int, path: *const c_char, out: *mut c_void, room: c_ulong) -> c_long {
        let Some(mount) = mount(index) else { return -1 };
        mount.read(path, core::slice::from_raw_parts_mut(out.cast(), room as usize))
    }
    unsafe fn blockdev_mount_pread(
        index: c_int, path: *const c_char, out: *mut c_void, room: c_ulong, offset: c_ulong,
    ) -> c_long {
        let Some(mount) = mount(index) else { return -1 };
        mount.read_at(path, offset, core::slice::from_raw_parts_mut(out.cast(), room as usize))
    }
    unsafe fn blockdev_mount_isdir(index: c_int, path: *const c_char) -> c_int {
        let Some(mount) = mount(index) else { return 0 };
        let v = mount.volume();
        match mount.kind {
            Kind::Ext2 => ext2_isdir_path(v.read, v.context, v.start, path),
            Kind::Iso9660 => mount.iso().and_then(|volume| volume.find(text(path))).map_or(-1, |found| found.is_directory.into()),
            Kind::Fat => mount.fat().and_then(|volume| volume.find(text(path))).is_some_and(|found| found.is_directory).into(),
        }
    }
    unsafe fn blockdev_mount_stat(
        index: c_int, path: *const c_char, size: *mut u32, is_directory: *mut c_int, inode: *mut u32, modified: *mut u32,
        links: *mut u32, mode: *mut u32,
    ) -> c_int {
        for unknown in [inode, modified, links, mode] {
            if let Some(unknown) = unknown.as_mut() {
                *unknown = 0;
            }
        }
        let Some(mount) = mount(index) else { return -1 };
        let v = mount.volume();
        match mount.kind {
            Kind::Ext2 => {
                ext2_stat_path(v.read, v.context, v.start, path, size, is_directory, inode, modified, links, mode)
            }
            Kind::Iso9660 | Kind::Fat => {
                let path = text(path);
                let found = if mount.kind == Kind::Fat {
                    mount.fat().and_then(|volume| volume.find(path)).map(|found| (found.size, found.is_directory))
                } else {
                    mount.iso().and_then(|volume| volume.find(path)).map(|found| (found.size, found.is_directory))
                };
                let Some(found) = found else { return -1 };
                if let Some(size) = size.as_mut() {
                    *size = found.0;
                }
                if let Some(is_directory) = is_directory.as_mut() {
                    *is_directory = found.1.into();
                }
                0
            }
        }
    }
}

export! {
    unsafe fn blockdev_mount_link_stat(
        index: c_int, path: *const c_char, size: *mut u32, inode: *mut u32, modified: *mut u32, links: *mut u32,
        mode: *mut u32,
    ) -> c_int {
        on_ext2(index, -1, |v| {
            ext2_link_stat_path(v.read, v.context, v.start, path, size, inode, modified, links, mode)
        })
    }
    unsafe fn blockdev_mount_readlink(index: c_int, path: *const c_char, out: *mut c_void, room: c_ulong) -> c_long {
        on_ext2(index, -1, |v| ext2_readlink_path(v.read, v.context, v.start, path, out, room))
    }
    unsafe fn blockdev_mount_seek_data_hole(index: c_int, path: *const c_char, from: c_long, to_hole: c_int) -> c_long {
        on_ext2(index, -2, |v| ext2_seek_data_hole(v.read, v.context, v.start, path, from, to_hole))
    }
    unsafe fn blockdev_mount_fiemap(index: c_int, path: *const c_char, out: *mut ext2_extent_t, most: c_int) -> c_int {
        on_ext2(index, -1, |v| ext2_fiemap(v.read, v.context, v.start, path, out, most))
    }
    unsafe fn blockdev_mount_getxattr(
        index: c_int, path: *const c_char, name: *const c_char, out: *mut c_void, room: c_ulong,
    ) -> c_long {
        on_ext2(index, -1, |v| ext2_getxattr(v.read, v.context, v.start, path, name, out, room))
    }
    unsafe fn blockdev_mount_listxattr(index: c_int, path: *const c_char, out: *mut c_char, room: c_ulong) -> c_long {
        on_ext2(index, -1, |v| ext2_listxattr(v.read, v.context, v.start, path, out, room))
    }
}

export! {
    unsafe fn blockdev_mount_write(index: c_int, path: *const c_char, data: *const c_void, len: c_ulong) -> c_long {
        change_ext2(index, |v| ext2_write_path(v.read, v.write, v.context, v.start, path, data, len))
    }
    unsafe fn blockdev_mount_pwrite(
        index: c_int, path: *const c_char, data: *const c_void, len: c_ulong, offset: u64,
    ) -> c_long {
        change_ext2(index, |v| ext2_pwrite_path(v.read, v.write, v.context, v.start, path, offset, data, len))
    }
    unsafe fn blockdev_mount_remove(index: c_int, path: *const c_char) -> c_long {
        change_ext2(index, |v| ext2_unlink_path(v.read, v.write, v.context, v.start, path))
    }
    unsafe fn blockdev_mount_mkdir(index: c_int, path: *const c_char) -> c_long {
        change_ext2(index, |v| ext2_mkdir_path(v.read, v.write, v.context, v.start, path))
    }
    unsafe fn blockdev_mount_symlink(index: c_int, path: *const c_char, target: *const c_char) -> c_long {
        change_ext2(index, |v| ext2_symlink_path(v.read, v.write, v.context, v.start, path, target))
    }
    unsafe fn blockdev_mount_link(index: c_int, from: *const c_char, to: *const c_char) -> c_long {
        change_ext2(index, |v| ext2_link_path(v.read, v.write, v.context, v.start, from, to))
    }
    unsafe fn blockdev_mount_rename(index: c_int, from: *const c_char, to: *const c_char) -> c_long {
        change_ext2(index, |v| ext2_rename_path(v.read, v.write, v.context, v.start, from, to))
    }
    unsafe fn blockdev_mount_rename2(index: c_int, from: *const c_char, to: *const c_char, flags: c_int) -> c_long {
        change_ext2(index, |v| ext2_rename2_path(v.read, v.write, v.context, v.start, from, to, flags))
    }
    unsafe fn blockdev_mount_truncate(index: c_int, path: *const c_char, len: u64) -> c_long {
        change_ext2(index, |v| ext2_truncate_path(v.read, v.write, v.context, v.start, path, len))
    }
    unsafe fn blockdev_mount_utimes(index: c_int, path: *const c_char, read: c_long, modified: c_long) -> c_long {
        change_ext2(index, |v| ext2_utimes_path(v.read, v.write, v.context, v.start, path, read, modified))
    }
    unsafe fn blockdev_mount_chmod(index: c_int, path: *const c_char, mode: u32) -> c_long {
        change_ext2(index, |v| ext2_chmod_path(v.read, v.write, v.context, v.start, path, mode))
    }
    unsafe fn blockdev_mount_chown(index: c_int, path: *const c_char, user: c_long, group: c_long) -> c_long {
        change_ext2(index, |v| ext2_chown_path(v.read, v.write, v.context, v.start, path, user, group))
    }
    unsafe fn blockdev_mount_punch(index: c_int, path: *const c_char, offset: u64, len: u64) -> c_long {
        change_ext2(index, |v| ext2_punch_hole(v.read, v.write, v.context, v.start, path, offset, len))
    }
    unsafe fn blockdev_mount_setxattr(
        index: c_int, path: *const c_char, name: *const c_char, value: *const c_void, len: c_ulong,
    ) -> c_long {
        change_ext2(index, |v| ext2_setxattr(v.read, v.write, v.context, v.start, path, name, value, len))
    }
    unsafe fn blockdev_mount_removexattr(index: c_int, path: *const c_char, name: *const c_char) -> c_long {
        change_ext2(index, |v| ext2_removexattr(v.read, v.write, v.context, v.start, path, name))
    }
}
