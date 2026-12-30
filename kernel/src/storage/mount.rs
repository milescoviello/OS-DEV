pub mod ext2;
pub mod volatile;

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::fmt::{self, Write};
use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};

use disk::ext2::{LastUse, Space, Volume, WayOut};
use disk::{Disk, fat, iso};
use ext2::Files;
use volatile::Volatile;

use super::driver::Driver;
use super::known_names::NAMES;
use super::list::volume_starts;
use super::memory::{Memory, loaded};
use super::{Device, cache, devices, find_all_once, loops, names};
use crate::files::open_path::{self, Place};
use crate::files::{Entry, Error, FileSystem, Kind, Path, Result, Run, Status, Time, binds};
use crate::lock::{Lock, TaskGuard, TaskLock};
use crate::log;
use crate::once::Once;

const MOST_MOUNTS: usize = 16;
const SMALLEST_IMAGE: usize = 1024;
const MOST_LISTED: usize = 32;

#[derive(Clone, Copy)]
enum Source {
    Device(&'static Device),
    Memory(Memory),
    Volatile(&'static Volatile),
}

enum Format {
    Fat,
    Ext2(Volume<Source>),
    Iso9660,
}

pub struct Mount {
    pub index: usize,
    source: Source,
    start: u64,
    /// Nothing while a program writes to the disk itself. A format stays in memory for good, because calls use it.
    format: Lock<Option<&'static Format>>,
    is_marked: AtomicBool,
    needs_check: AtomicBool,
    turn: TaskLock<()>,
}

static MOUNTS: [Once<Mount>; MOST_MOUNTS] = [const { Once::new() }; MOST_MOUNTS];
static COUNT: AtomicUsize = AtomicUsize::new(0);
static ADDING: TaskLock<()> = TaskLock::new(());
static ROOT_NAME: Once<Vec<u8>> = Once::new();
static IS_SCANNED: Once<()> = Once::new();

impl Disk for Source {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        match self {
            Self::Device(device) => device.read(first, out),
            Self::Memory(memory) => memory.read(first, out),
            Self::Volatile(volatile) => volatile.read(first, out),
        }
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        match self {
            Self::Device(device) => device.write(first, data),
            Self::Memory(memory) => memory.write(first, data),
            Self::Volatile(volatile) => volatile.write(first, data),
        }
    }

    fn write_later(&self, first: u64, data: &[u8]) -> Option<()> {
        match self {
            Self::Device(device) => device.write_later(first, data),
            Self::Memory(_) | Self::Volatile(_) => self.write(first, data),
        }
    }

    fn flush(&self) -> Option<()> {
        match self {
            Self::Device(device) => device.flush(),
            Self::Memory(_) | Self::Volatile(_) => Some(()),
        }
    }

    fn make_room(&self, bytes: usize) {
        if let Self::Device(device) = self {
            device.make_room(bytes);
        }
    }

    fn read_again(&self, first: u64, out: &mut [u8]) -> Option<()> {
        match self {
            Self::Device(device) => device.read_again(first, out),
            Self::Memory(_) | Self::Volatile(_) => self.read(first, out),
        }
    }

    fn forget(&self, first: u64, count: u64) {
        if let Self::Volatile(volatile) = self {
            volatile.forget(first, count);
        }
    }
}

fn format_of(source: Source, start: u64) -> Option<Format> {
    match Volume::open(source, start) {
        Ok(volume) => return Some(Format::Ext2(volume)),
        Err(disk::ext2::Error::Unsupported) => {
            log!("[mount] the ext2 volume at LBA {start} has features that the driver lacks")
        }
        Err(_) => {}
    }
    if iso::Volume::open(source, start).is_some() {
        return Some(Format::Iso9660);
    }
    fat::Volume::open(source, start).map(|_| Format::Fat)
}

fn open(source: Source, start: u64, index: usize) -> Option<Format> {
    Some(match format_of(source, start)? {
        Format::Ext2(volume) => {
            Format::Ext2(volume.keep_open_files(index as u32, open_path::is_open).remember_names(&NAMES))
        }
        other => other,
    })
}

fn add(source: Source, start: u64) -> Option<&'static Mount> {
    let _turn = ADDING.lock();
    let index = COUNT.load(Relaxed);
    let format = open(source, start, index)?;
    let place = MOUNTS.get(index)?;
    let mount = place.get(|| Mount::new(index, source, start, format));
    COUNT.store(index + 1, Release);
    Some(mount)
}

impl Format {
    fn keep(self) -> &'static Self {
        Box::leak(Box::new(self))
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Fat => "fat",
            Self::Ext2(_) => "ext2",
            Self::Iso9660 => "iso9660",
        }
    }
}

/// Linux programs have the second volume as their root, so it is found by its name before the others get a number.
pub fn use_as_root(name: &[u8]) {
    ROOT_NAME.get(|| name.to_vec());
}

fn mount_loaded(images: impl Iterator<Item = Memory>) {
    for image in images {
        match add(Source::Memory(image), 0) {
            Some(mount) => {
                log!("[mount] disk{} = an image from the boot loader, fstype {}", mount.index + 1, mount.kind())
            }
            None => log!("[mount] an image from the boot loader has no volume"),
        }
    }
}

fn possible_starts(device: &'static Device) -> impl Iterator<Item = u64> {
    let is_first_missing = volume_starts(device).all(|start| start != 0);
    volume_starts(device).chain(is_first_missing.then_some(0))
}

fn is_named(device: &'static Device, start: u64, name: &[u8]) -> bool {
    Volume::open(Source::Device(device), start).is_ok_and(|volume| volume.name() == name)
}

fn mount_root() {
    let Some(name) = ROOT_NAME.done() else { return };
    let mut all = devices().flat_map(|device| possible_starts(device).map(move |start| (device, start)));
    let found = all.find(|&(device, start)| is_named(device, start, name));
    match found.and_then(|(device, start)| add(Source::Device(device), start)) {
        Some(mount) => {
            log!("[mount] disk{} = the volume {}", mount.index + 1, name.escape_ascii());
            mount.start_use();
            mount.delete_all_unnamed();
        }
        None => log!("[mount] no volume has the name {}", name.escape_ascii()),
    }
}

pub fn place_of(index: usize) -> Option<(usize, u64)> {
    let mount = nth(index)?;
    if let Source::Device(device) = mount.source { Some((device.index, mount.start)) } else { None }
}

/// What a program has written there since the last look can be another volume, or the first one.
pub fn at(device: usize, start: u64) -> Option<usize> {
    let found = mounts().find(|mount| mount.start == start && mount.is_on(device, &(start..start + 1)));
    let Some(mount) = found else {
        let device = devices().find(|other| other.index == device)?;
        return add(Source::Device(device), start).map(|mount| mount.index);
    };
    if mount.format().is_none() {
        let format = open(mount.source, start, mount.index)?;
        *mount.format.lock() = Some(format.keep());
    }
    Some(mount.index)
}

pub fn is_any_in_use(device: usize, sectors: &Range<u64>) -> bool {
    mounts().any(|mount| mount.is_on(device, sectors) && mount.format().is_some() && mount.is_in_use())
}

pub fn let_go(device: usize, sectors: &Range<u64>) {
    mounts().filter(|mount| mount.is_on(device, sectors)).for_each(Mount::let_go);
}

impl Mount {
    fn new(index: usize, source: Source, start: u64, format: Format) -> Self {
        let (is_marked, needs_check) = (AtomicBool::new(false), AtomicBool::new(false));
        let turn = TaskLock::new(());
        Self { index, source, start, format: Lock::new(Some(format.keep())), is_marked, needs_check, turn }
    }

    /// The mark on the disk goes only with a proper end, so the next start knows of a power cut.
    fn mark(&self) {
        let (Source::Device(_), Some(Format::Ext2(volume))) = (self.source, self.format()) else { return };
        if self.is_marked.swap(true, AcqRel) {
            return;
        }
        let is_cut_short = volume.start_use() != Ok(LastUse::Proper);
        self.needs_check.store(is_cut_short, Relaxed);
        if is_cut_short {
            log!("[mount] disk{} was not left properly, so it should be checked", self.index + 1);
        }
    }

    pub fn start_use(&self) {
        let _others_wait = self.turn.lock();
        self.mark();
    }

    fn unmark(&self) {
        if let Some(Format::Ext2(volume)) = self.format()
            && self.is_marked.swap(false, AcqRel)
            && !self.needs_check.load(Relaxed)
            && volume.end_use().is_err()
        {
            log!("[mount] disk{}: its proper end could not be noted", self.index + 1);
        }
    }

    pub fn end_use_if_nobody_is_left(&self) {
        if !self.is_in_use() {
            let _others_wait = self.turn.lock();
            self.unmark();
        }
    }

    fn format(&self) -> Option<&'static Format> {
        *self.format.lock()
    }

    pub fn kind(&self) -> &'static str {
        self.format().map_or("nothing", Format::name)
    }

    /// The first volume is this system's own, and Linux programs have the second one as their root.
    fn is_in_use(&self) -> bool {
        const NEVER_LET_GO: usize = 2;
        let name = alloc::format!("/disk{}", self.index + 1);
        self.index < NEVER_LET_GO || open_path::is_any_open(self.index) || binds::leads_to(name.as_bytes())
    }

    pub fn can_change(&self) -> bool {
        matches!(self.format(), Some(Format::Ext2(volume)) if volume.can_change())
    }

    fn is_on(&self, device: usize, sectors: &Range<u64>) -> bool {
        matches!(self.source, Source::Device(own) if own.index == device) && sectors.contains(&self.start)
    }

    fn let_go(&self) {
        let had_format = self.format.lock().take().is_some();
        if had_format {
            log!("[mount] disk{} is let go, because a program writes to its disk", self.index + 1);
            super::drop_caches(true, true);
        }
    }

    fn loop_number(&self) -> Option<usize> {
        match self.source {
            Source::Device(Device { driver: Driver::Loop(number), .. }) => Some(*number),
            _ => None,
        }
    }

    pub fn flush(&self) -> Option<()> {
        self.source.flush()
    }

    pub fn detach_if_wanted(&self) {
        let Source::Device(device) = self.source else { return };
        let ends = |&number: &usize| loops::setup(number).is_some_and(|setup| setup.ends_with_mount);
        if let Some(number) = self.loop_number().filter(ends)
            && !is_any_in_use(device.index, &(0..u64::MAX))
        {
            _ = loops::detach(number);
        }
    }

    fn is_at(&self, device: &Device, start: u64) -> bool {
        self.start == start && matches!(self.source, Source::Device(own) if own.index == device.index)
    }
}

pub(super) fn mount_from(first: usize) {
    for device in devices().skip(first) {
        for start in possible_starts(device) {
            if known().any(|mount| mount.is_at(device, start)) {
                continue;
            }
            let (index, name) = (device.index, device.name());
            let Some(mount) = add(Source::Device(device), start) else {
                log!("[mount] blockdev {index} ({name}) has no volume at LBA {start}");
                continue;
            };
            let (number, kind) = (mount.index + 1, mount.kind());
            log!("[mount] disk{number} = blockdev {index} ({name}) at LBA {start}, fstype {kind}");
        }
    }
}

fn known() -> impl Iterator<Item = &'static Mount> {
    MOUNTS.iter().take(COUNT.load(Acquire)).filter_map(Once::done)
}

/// The first look at all disks gives the root its number, so nothing is mounted before that.
pub(super) fn is_scanned() -> bool {
    IS_SCANNED.done().is_some()
}

fn mounts() -> impl Iterator<Item = &'static Mount> {
    IS_SCANNED.get(|| {
        find_all_once();
        mount_loaded(loaded().take(1));
        mount_root();
        mount_loaded(loaded().skip(1));
        mount_from(0);
    });
    known()
}

pub fn nth(index: usize) -> Option<&'static Mount> {
    if volatile::is_one(index) { volatile::nth(index) } else { mounts().nth(index) }
}

pub fn by_name(path: &[u8]) -> Option<(&'static Mount, &[u8])> {
    let path = path.strip_prefix(b"disk")?;
    let (number, rest) = path.split_at(path.iter().position(|&byte| byte == b'/').unwrap_or(path.len()));
    let is_number = number.iter().all(u8::is_ascii_digit) && !number.starts_with(b"0");
    let index = str::from_utf8(number).ok().filter(|_| is_number)?.parse::<usize>().ok()?.checked_sub(1)?;
    Some((nth(index)?, rest.strip_prefix(b"/").unwrap_or(rest)))
}

impl Mount {
    fn fat(&self) -> Option<fat::Volume<Source>> {
        fat::Volume::open(self.source, self.start)
    }

    fn iso(&self) -> Option<iso::Volume<Source>> {
        iso::Volume::open(self.source, self.start)
    }

    fn ext2(&self) -> Result<Files<'_>> {
        let Some(Format::Ext2(volume)) = self.format() else { return Err(Error::Failed) };
        Ok(Files { volume, turn: &self.turn })
    }

    fn find(&self, path: &[u8]) -> Option<(u32, bool)> {
        if matches!(self.format(), Some(Format::Fat)) {
            self.fat()?.find(path).map(|found| (found.size, found.is_directory))
        } else {
            self.iso()?.find(path).map(|found| (found.size, found.is_directory))
        }
    }

    pub fn delete_unnamed(&self, inode: u32) -> Option<()> {
        self.ext2().ok()?.delete_unnamed(inode).ok()
    }

    /// What was open when the machine stopped still takes room. Only a volume that programs use is changed for that.
    fn delete_all_unnamed(&self) {
        match self.ext2().map(ext2::Files::delete_all_unnamed) {
            Ok(Ok(count)) if count > 0 => {
                log!("[mount] disk{}: {count} files without a name are deleted", self.index + 1);
            }
            Ok(Err(_)) => log!("[mount] disk{}: files without a name could not be deleted", self.index + 1),
            _ => {}
        }
    }

    pub fn forget_cached(&self) {
        if let Source::Device(device) = self.source {
            device.write_waiting();
            cache::forget_owner(device.cache_owner());
        }
    }
}

impl FileSystem for Mount {
    fn keeps_files(&self) -> bool {
        true
    }

    fn place_of_link(&self, path: &Path) -> Result<Place> {
        Ok(Place { mount: self.index, inode: self.ext2()?.link(path)? })
    }

    fn way_out(&self, path: &Path) -> Result<Option<WayOut>> {
        if let Some(Format::Ext2(volume)) = self.format() { Ok(volume.way_out(path.bytes())?) } else { Ok(None) }
    }

    fn mount_with_inodes(&self) -> Option<usize> {
        self.ext2().ok().map(|_| self.index)
    }

    fn read(&self, path: &Path, offset: u64, out: &mut [u8]) -> Result<usize> {
        let len = match self.format().ok_or(Error::Failed)? {
            Format::Ext2(_) => return self.ext2()?.read(path, offset, out),
            Format::Iso9660 => self.iso().and_then(|volume| volume.read(path.bytes(), offset, out)),
            Format::Fat => self.fat().and_then(|volume| volume.read(path.bytes(), offset, out)),
        };
        len.ok_or(Error::Failed)
    }

    fn status(&self, path: &Path, follows: bool) -> Result<Status> {
        if let Some(Format::Ext2(_)) = self.format() {
            return self.ext2()?.status(path, follows);
        }
        let (size, is_directory) = self.find(path.bytes()).ok_or(Error::Failed)?;
        let (kind, permissions) = if is_directory { (Kind::Directory, 0o755) } else { (Kind::File, 0o644) };
        Ok(Status { size: size.into(), ..Status::new(kind, permissions) })
    }

    fn list(&self, path: &Path, show: &mut dyn FnMut(&Entry) -> bool) -> Result<()> {
        match self.format().ok_or(Error::Failed)? {
            Format::Ext2(_) => self.ext2()?.list(path, show),
            Format::Iso9660 => {
                let list = |volume: iso::Volume<Source>| {
                    volume.list(path.bytes(), |name, found| {
                        let size = if found.is_directory { 0 } else { found.size };
                        show(&Entry { is_directory: found.is_directory, ..Entry::new(name, size.into()) })
                    })
                };
                self.iso().and_then(list).ok_or(Error::Failed)
            }
            Format::Fat => {
                if let Some(volume) = self.fat() {
                    volume.list(path.bytes(), |entry| {
                        let size = if entry.is_directory() { 0 } else { entry.size() };
                        show(&Entry {
                            is_directory: entry.is_directory(),
                            ..Entry::new(entry.name().bytes(), size.into())
                        })
                    });
                }
                Ok(())
            }
        }
    }

    fn write(&self, path: &Path, data: &[u8]) -> Result<usize> {
        self.ext2()?.write(path, data)
    }

    fn write_at(&self, path: &Path, offset: u64, data: &[u8]) -> Result<usize> {
        self.ext2()?.write_at(path, offset, data)
    }

    fn remove(&self, path: &Path) -> Result<()> {
        self.ext2()?.remove(path)
    }

    fn make_directory(&self, path: &Path) -> Result<()> {
        self.ext2()?.make_directory(path)
    }

    fn make_link(&self, path: &Path, target: &[u8]) -> Result<()> {
        self.ext2()?.make_link(path, target)
    }

    fn make_device(&self, path: &Path, is_disk: bool, number: [u32; 2]) -> Result<()> {
        self.ext2()?.make_device(path, is_disk, number)
    }

    fn make_socket(&self, path: &Path) -> Result<()> {
        self.ext2()?.make_socket(path)
    }

    fn make_pipe(&self, path: &Path) -> Result<()> {
        self.ext2()?.make_pipe(path)
    }

    fn read_link(&self, path: &Path, out: &mut [u8]) -> Result<usize> {
        self.ext2()?.read_link(path, out)
    }

    fn add_name(&self, path: &Path, new: &Path) -> Result<()> {
        self.ext2()?.add_name(path, new)
    }

    fn rename(&self, path: &Path, new: &Path, flags: c_int) -> Result<()> {
        self.ext2()?.rename(path, new, flags)
    }

    fn resize(&self, path: &Path, size: u64) -> Result<()> {
        self.ext2()?.resize(path, size)
    }

    fn punch(&self, path: &Path, offset: u64, len: u64) -> Result<u32> {
        self.ext2()?.punch(path, offset, len)
    }

    fn seek(&self, path: &Path, from: u64, to_hole: bool) -> Result<Option<u64>> {
        self.ext2().map_err(|_| Error::Unsupported)?.seek(path, from, to_hole)
    }

    fn list_runs(&self, path: &Path, show: &mut dyn FnMut(Run) -> bool) -> Result<()> {
        self.ext2()?.list_runs(path, show)
    }

    fn set_times(&self, path: &Path, read: Option<Time>, modified: Option<Time>) -> Result<()> {
        self.ext2()?.change_inode(path, |inode| {
            read.into_iter().for_each(|time| inode.set_time_read(time));
            modified.into_iter().for_each(|time| inode.set_time_modified(time));
        })
    }

    fn space(&self) -> Option<Space> {
        self.ext2().ok()?.volume.space().ok()
    }

    fn set_permissions(&self, path: &Path, permissions: u16) -> Result<()> {
        self.ext2()?.change_inode(path, |inode| inode.set_permissions(permissions))
    }

    fn set_owner(&self, path: &Path, user: Option<u32>, group: Option<u32>) -> Result<()> {
        self.ext2()?.change_inode(path, |inode| {
            user.into_iter().for_each(|user| inode.set_user(user));
            group.into_iter().for_each(|group| inode.set_group(group));
        })
    }

    fn attribute(&self, path: &Path, name: &[u8], out: &mut [u8]) -> Result<usize> {
        self.ext2()?.attribute(path, name, out)
    }

    fn list_attributes(&self, path: &Path, out: &mut [u8]) -> Result<usize> {
        self.ext2()?.list_attributes(path, out)
    }

    fn set_attribute(&self, path: &Path, name: &[u8], value: Option<&[u8]>) -> Result<()> {
        self.ext2()?.set_attribute(path, name, value)
    }
}

/// When the machine goes on after all, the volumes are in use again.
pub struct AllLeft([Option<TaskGuard<'static, ()>>; MOST_MOUNTS]);

/// A change of a volume in an image changes the volume with the file of the image, too.
fn those_in_images(is_wanted: bool) -> impl Iterator<Item = &'static Mount> {
    known().filter(move |mount| mount.loop_number().is_some() == is_wanted)
}

impl AllLeft {
    pub fn new() -> Self {
        let mut turns = [const { None }; MOST_MOUNTS];
        for mount in those_in_images(true).chain(those_in_images(false)) {
            turns[mount.index] = Some(mount.turn.lock());
            mount.unmark();
        }
        Self(turns)
    }
}

impl Drop for AllLeft {
    fn drop(&mut self) {
        for mount in those_in_images(false).chain(those_in_images(true)) {
            if mount.is_in_use() {
                mount.mark();
            }
            self.0[mount.index] = None;
        }
    }
}

pub fn is_on_loop(index: usize) -> bool {
    nth(index).is_some_and(|mount| mount.loop_number().is_some())
}

pub fn print_to_check(out: &mut dyn Write) -> fmt::Result {
    for mount in known().filter(|mount| mount.needs_check.load(Relaxed)) {
        if let Some((name, _)) = names::of_volume(mount.index) {
            writeln!(out, "{name}")?;
        }
    }
    Ok(())
}

pub fn first_ext2_volume() -> Option<&'static Mount> {
    mounts().find(|mount| matches!(mount.format(), Some(Format::Ext2(_))))
}

pub fn log_other_volumes(mut show: impl FnMut(&[u8], Option<u64>)) -> usize {
    let mut count = 0;
    for mount in mounts().filter(|mount| !matches!(mount.format(), None | Some(Format::Fat))) {
        let is_ext2 = matches!(mount.format(), Some(Format::Ext2(_)));
        let (kind, access) = if is_ext2 { ("ext2", "read-write") } else { ("ISO 9660", "read-only") };
        let mut entries = 0;
        let each = |show: &mut dyn FnMut(&Entry)| {
            let mut left = MOST_LISTED;
            _ = mount.list(&Path::EMPTY, &mut |entry| {
                show(entry);
                left -= 1;
                left > 0
            });
        };
        each(&mut |_| entries += 1);
        let noun = if entries == 1 { "entry" } else { "entries" };
        log!("    {kind} volume mounted ({access}) as /disk{}: {entries} root {noun}", mount.index + 1);
        each(&mut |entry| show(entry.name, (!entry.is_directory).then_some(entry.size)));
        count += 1;
    }
    count
}

pub fn print_all(out: &mut dyn Write) -> fmt::Result {
    if mounts().next().is_none() {
        return writeln!(out, "no FAT32 disk volumes found");
    }
    for (number, mount) in (1..).zip(mounts()) {
        let name = if let Source::Device(device) = mount.source { device.name() } else { "memory" };
        writeln!(out, "  /disk{number}  on {name} @ LBA {}  (read-only)", mount.start)?;
    }
    Ok(())
}

/// The image stays in memory, because a mounted volume is never taken away again.
pub fn mount_image(image: Vec<u8>) -> Option<usize> {
    if image.len() < SMALLEST_IMAGE {
        return None;
    }
    // The disks come first, whenever the first image is mounted.
    _ = mounts();
    let image = Vec::leak(image);
    let (start, len) = (image.as_mut_ptr(), image.len());
    // SAFETY: the image was given away above.
    let mounted = add(Source::Memory(unsafe { Memory::new(start, len) }), 0);
    if mounted.is_none() {
        // SAFETY: this is the image from above, and no volume has it.
        drop(unsafe { Vec::from_raw_parts(start, len, len) });
    }
    mounted.map(|mount| mount.index)
}
