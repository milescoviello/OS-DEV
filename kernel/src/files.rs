pub mod binds;
mod check;
pub mod directory;
mod memory;
pub mod overlay;
mod path;
pub mod records;
mod services;
mod snapshots;
mod system;

use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};

use capi::export;
use capi::memory::{slice, slice_mut, text};

use crate::bindings::{ext2_extent_t, statx, vfs_dirent};
use crate::trace;
pub use directory::boot_cluster;
pub use path::Path;
pub use system::window::Window;

pub type Result<T> = core::result::Result<T, Error>;

const LINKS_TO_FOLLOW: usize = 8;
const SECTOR: u64 = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Failed,
    Exists,
    Unsupported,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
    Link,
    Device,
}

#[derive(Clone, Copy)]
pub struct Status {
    pub mode: u32,
    pub links: u32,
    pub size: u64,
    pub modified: u64,
    pub inode: u32,
    pub device: u64,
}

pub struct Entry<'a> {
    pub name: &'a [u8],
    pub size: u32,
    pub is_directory: bool,
    pub date_and_time: (u16, u16),
}

pub struct Run {
    pub offset_in_file: u64,
    pub offset_on_disk: u64,
    pub bytes: u64,
}

/// What a path leads to. A file system leaves out what it cannot do.
pub trait FileSystem: Sync {
    fn read(&self, _: &Path, _offset: u64, _: &mut [u8]) -> Result<usize> {
        Err(Error::Failed)
    }
    /// For a program that asks once and takes what fits. Of a log that is the newest part.
    fn read_once(&self, path: &Path, out: &mut [u8]) -> Result<usize> {
        self.read(path, 0, out)
    }
    fn status(&self, _: &Path, _follows: bool) -> Result<Status> {
        Err(Error::Failed)
    }
    fn list(&self, _: &Path, _show: &mut dyn FnMut(&Entry) -> bool) -> Result<()> {
        Err(Error::Failed)
    }
    fn write(&self, _: &Path, _: &[u8]) -> Result<usize> {
        Err(Error::Failed)
    }
    fn write_at(&self, _: &Path, _offset: u64, _: &[u8]) -> Result<usize> {
        Err(Error::Unsupported)
    }
    fn remove(&self, _: &Path) -> Result<()> {
        Err(Error::Failed)
    }
    fn make_directory(&self, _: &Path) -> Result<()> {
        Err(Error::Failed)
    }
    fn make_link(&self, _: &Path, _target: &[u8]) -> Result<()> {
        Err(Error::Failed)
    }
    fn read_link(&self, _: &Path, _: &mut [u8]) -> Result<usize> {
        Err(Error::Failed)
    }
    fn add_name(&self, _: &Path, _new: &Path) -> Result<()> {
        Err(Error::Failed)
    }
    fn rename(&self, _: &Path, _new: &Path, _flags: c_int) -> Result<()> {
        Err(Error::Failed)
    }
    fn resize(&self, _: &Path, _size: u64) -> Result<()> {
        Err(Error::Failed)
    }
    fn punch(&self, _: &Path, _offset: u64, _len: u64) -> Result<u32> {
        Err(Error::Failed)
    }
    fn seek(&self, _: &Path, _from: u64, _to_hole: bool) -> Result<Option<u64>> {
        Err(Error::Unsupported)
    }
    fn list_runs(&self, _: &Path, _show: &mut dyn FnMut(Run) -> bool) -> Result<()> {
        Err(Error::Failed)
    }
    fn set_times(&self, _: &Path, _read: Option<u32>, _modified: Option<u32>) -> Result<()> {
        Err(Error::Failed)
    }
    fn set_permissions(&self, _: &Path, _: u16) -> Result<()> {
        Err(Error::Failed)
    }
    fn set_owner(&self, _: &Path, _user: Option<u16>, _group: Option<u16>) -> Result<()> {
        Err(Error::Failed)
    }
    fn attribute(&self, _: &Path, _name: &[u8], _: &mut [u8]) -> Result<usize> {
        Err(Error::Failed)
    }
    fn list_attributes(&self, _: &Path, _: &mut [u8]) -> Result<usize> {
        Err(Error::Failed)
    }
    fn set_attribute(&self, _: &Path, _name: &[u8], _value: Option<&[u8]>) -> Result<()> {
        Err(Error::Failed)
    }
    fn is_ready(&self, _: &Path) -> bool {
        true
    }
    fn target(&self, _: &Path) -> Option<Path> {
        None
    }
    fn keeps_files(&self) -> bool {
        false
    }
}

impl Status {
    const KIND: u32 = 0xF000;

    pub fn new(kind: Kind, permissions: u32) -> Self {
        let kind = match kind {
            Kind::File => 0x8000,
            Kind::Directory => 0x4000,
            Kind::Link => 0xA000,
            Kind::Device => 0x2000,
        };
        Self { mode: kind | permissions, links: 1, size: 0, modified: 0, inode: 0, device: 0 }
    }

    pub fn is_directory(&self) -> bool {
        self.mode & Self::KIND == 0x4000
    }

    fn shown(&self, path: &Path) -> statx {
        let inode = if self.inode == 0 { path.hash() } else { self.inode };
        statx {
            stx_mode: self.mode,
            stx_nlink: if self.is_directory() { self.links.max(2) } else { self.links },
            stx_size: self.size,
            stx_blocks: self.size.div_ceil(SECTOR),
            stx_mtime: self.modified,
            stx_ctime: self.modified,
            stx_atime: self.modified,
            stx_ino: inode,
            stx_blksize: SECTOR as u32,
            stx_rdev: self.device,
        }
    }
}

impl<'a> Entry<'a> {
    pub fn new(name: &'a [u8], size: u32) -> Self {
        Self { name, size, is_directory: false, date_and_time: (0, 0) }
    }

    fn shown(&self, marks_directories: bool) -> vfs_dirent {
        let mut shown = vfs_dirent { name: [0; 256], size: self.size, date: 0, time: 0 };
        (shown.date, shown.time) = self.date_and_time;
        let last = shown.name.len() - 1;
        let slash = (marks_directories && self.is_directory).then_some(&b'/');
        shown.name[..last]
            .iter_mut()
            .zip(self.name.iter().chain(slash))
            .for_each(|(to, byte)| *to = byte.cast_signed());
        shown
    }
}

fn on<T>(name: &[u8], run: impl FnOnce(&dyn FileSystem, &Path) -> Result<T>) -> Result<T> {
    let (system, path) = directory::find(&binds::resolve(name)?)?;
    run(system, &path)
}

fn change<T>(name: &[u8], kind: u8, run: impl FnOnce(&dyn FileSystem, &Path) -> Result<T>) -> Result<T> {
    let name = binds::resolve(name)?;
    let (system, path) = directory::find(&name)?;
    let result = run(system, &path);
    if result.is_ok() && system.keeps_files() {
        trace::file_changed(kind, name.as_c());
    }
    result
}

fn change_both(
    name: &[u8],
    new: &[u8],
    kind: u8,
    run: impl FnOnce(&dyn FileSystem, &Path, &Path) -> Result<()>,
) -> Result<()> {
    let (name, new) = (binds::resolve(name)?, binds::resolve(new)?);
    let ((system, path), (new_system, new_path)) = (directory::find(&name)?, directory::find(&new)?);
    if !core::ptr::addr_eq(system, new_system) {
        return Err(Error::Failed);
    }
    run(system, &path, &new_path)?;
    trace::file_changed(kind, new.as_c());
    Ok(())
}

fn on_target<T>(name: &[u8], run: impl FnOnce(&dyn FileSystem, &Path) -> Result<T>) -> Result<T> {
    let mut name = binds::resolve(name)?;
    for _ in 0..=LINKS_TO_FOLLOW {
        let (system, path) = directory::find(&name)?;
        match system.target(&path) {
            Some(target) => name = binds::resolve(target.bytes())?,
            None => return run(system, &path),
        }
    }
    Err(Error::Failed)
}

pub fn read_at(name: &[u8], offset: u64, out: &mut [u8]) -> Result<usize> {
    on_target(name, |system, path| system.read(path, offset, out))
}

pub fn read_once(name: &[u8], out: &mut [u8]) -> Result<usize> {
    on_target(name, |system, path| system.read_once(path, out))
}

pub fn write(name: &[u8], data: &[u8]) -> Result<usize> {
    change(name, b'w', |system, path| system.write(path, data))
}

pub fn write_at(name: &[u8], offset: u64, data: &[u8]) -> Result<usize> {
    on(name, |system, path| system.write_at(path, offset, data))
}

pub fn resize(name: &[u8], size: u64) -> Result<()> {
    change(name, b'w', |system, path| system.resize(path, size))
}

pub fn set_times(name: &[u8], read: Option<u32>, modified: Option<u32>) -> Result<()> {
    change(name, b'w', |system, path| system.set_times(path, read, modified))
}

pub fn seek(name: &[u8], from: u64, to_hole: bool) -> Option<u64> {
    match on(name, |system, path| system.seek(path, from, to_hole)) {
        Err(Error::Unsupported) => {
            let (status, _) = status(name, true).ok()?;
            (from < status.size).then_some(if to_hole { status.size } else { from })
        }
        found => found.ok()?,
    }
}

pub fn remove(name: &[u8]) -> Result<()> {
    change(name, b'd', |system, path| system.remove(path))
}

pub fn status(name: &[u8], follows: bool) -> Result<(Status, Path)> {
    let name = binds::resolve(name)?;
    let (system, path) = directory::find(&name)?;
    Ok((system.status(&path, follows)?, name))
}

pub fn forget_cached(name: &[u8]) {
    if let Some((mount, _)) = name.strip_prefix(b"/").and_then(crate::storage::mount::by_name) {
        mount.forget_cached();
    }
}

pub fn list(name: &[u8], show: &mut dyn FnMut(&Entry) -> bool) -> Result<()> {
    on(name, |system, path| system.list(path, show))
}

pub fn make_directory(name: &[u8]) -> Result<()> {
    change(name, b'm', |system, path| system.make_directory(path))
}

pub fn make_link(name: &[u8], target: &[u8]) -> Result<()> {
    change(name, b'l', |system, path| system.make_link(path, target))
}

pub fn read_link(name: &[u8], out: &mut [u8]) -> Result<usize> {
    on(name, |system, path| system.read_link(path, out))
}

pub fn add_name(name: &[u8], new: &[u8]) -> Result<()> {
    change_both(name, new, b'l', |system, path, new| system.add_name(path, new))
}

pub fn rename(name: &[u8], new: &[u8], flags: c_int) -> Result<()> {
    change_both(name, new, b'r', |system, path, new| system.rename(path, new, flags))
}

pub fn set_permissions(name: &[u8], permissions: u16) -> Result<()> {
    change(name, b'w', |system, path| system.set_permissions(path, permissions))
}

/// A negative number leaves that owner as it is.
pub fn set_owner(name: &[u8], user: c_long, group: c_long) -> Result<()> {
    let (user, group) = (unless_negative(user), unless_negative(group));
    change(name, b'w', |system, path| system.set_owner(path, user, group))
}

pub fn punch(name: &[u8], offset: u64, len: u64) -> Result<i64> {
    change(name, b'w', |system, path| system.punch(path, offset, len)).map(i64::from)
}

pub fn attribute(name: &[u8], attribute: &[u8], out: &mut [u8]) -> Result<usize> {
    on(name, |system, path| system.attribute(path, attribute, out))
}

pub fn list_attributes(name: &[u8], out: &mut [u8]) -> Result<usize> {
    on(name, |system, path| system.list_attributes(path, out))
}

pub fn set_attribute(name: &[u8], attribute: &[u8], value: &[u8]) -> Result<usize> {
    change(name, b'w', |system, path| system.set_attribute(path, attribute, Some(value))).map(|()| value.len())
}

pub fn remove_attribute(name: &[u8], attribute: &[u8]) -> Result<()> {
    change(name, b'w', |system, path| system.set_attribute(path, attribute, None))
}

/// Files that nothing waits for are always ready, even when they are not there.
pub fn is_ready(name: &[u8]) -> bool {
    on(name, |system, path| Ok(system.is_ready(path))).unwrap_or(true)
}

pub fn shown_status(name: &[u8], follows: bool) -> Option<statx> {
    let (status, path) = status(name, follows).ok()?;
    Some(status.shown(&path))
}

pub fn list_runs(name: &[u8], out: &mut [ext2_extent_t]) -> Option<usize> {
    let mut places = out.iter_mut();
    let mut count = 0;
    let listed = on(name, |system, path| {
        system.list_runs(path, &mut |run| {
            let Some(place) = places.next() else { return false };
            *place = ext2_extent_t { logical: run.offset_in_file, physical: run.offset_on_disk, length: run.bytes };
            count += 1;
            true
        })
    });
    listed.ok().map(|()| count)
}

fn list_for_c(name: &[u8], out: &mut [vfs_dirent], marks_directories: bool) -> Result<usize> {
    let mut places = out.iter_mut();
    let mut count = 0;
    list(name, &mut |entry| {
        let Some(place) = places.next() else { return false };
        *place = entry.shown(marks_directories);
        count += 1;
        true
    })?;
    Ok(count)
}

fn len(result: Result<usize>) -> c_long {
    result.map_or(-1, |len| len as c_long)
}

fn done(result: Result<()>) -> c_long {
    result.map_or(-1, |()| 0)
}

fn unless_negative<T: TryFrom<u64>>(value: c_long) -> Option<T> {
    u64::try_from(value).ok().and_then(|value| T::try_from(value).ok())
}

/// # Safety
/// `out` can be written to.
unsafe fn show_status(name: &[u8], follows: bool, out: *mut statx) -> c_int {
    let Some(shown) = shown_status(name, follows) else { return -1 };
    // SAFETY: passed on to the caller.
    unsafe { out.write(shown) };
    0
}

export! {
    unsafe fn vfs_read(name: *const c_char, out: *mut c_void, room: c_ulong) -> c_long {
        len(read_once(text(name), slice_mut(out.cast(), room as usize)))
    }
    unsafe fn vfs_pread(name: *const c_char, out: *mut c_void, room: c_ulong, offset: u64) -> c_long {
        len(read_at(text(name), offset, slice_mut(out.cast(), room as usize)))
    }
    unsafe fn vfs_write(name: *const c_char, data: *const c_void, size: c_ulong) -> c_long {
        len(write(text(name), slice(data.cast(), size as usize)))
    }
    unsafe fn vfs_pwrite(name: *const c_char, data: *const c_void, size: c_ulong, offset: u64) -> c_long {
        const UNSUPPORTED: c_long = -2;
        let data = slice(data.cast(), size as usize);
        match write_at(text(name), offset, data) {
            Err(Error::Unsupported) => UNSUPPORTED,
            result => len(result),
        }
    }
    unsafe fn vfs_remove(name: *const c_char) -> c_long { done(remove(text(name))) }
    unsafe fn vfs_mkdir(name: *const c_char) -> c_long {
        const EXISTS: c_long = -2;
        match make_directory(text(name)) {
            Err(Error::Exists) => EXISTS,
            result => done(result),
        }
    }
    unsafe fn vfs_symlink(name: *const c_char, target: *const c_char) -> c_long { done(make_link(text(name), text(target))) }
    unsafe fn vfs_readlink(name: *const c_char, out: *mut c_void, room: c_ulong) -> c_long { len(read_link(text(name), slice_mut(out.cast(), room as usize))) }
    unsafe fn vfs_link(name: *const c_char, new: *const c_char) -> c_long { done(add_name(text(name), text(new))) }
    unsafe fn vfs_rename2(name: *const c_char, new: *const c_char, flags: c_int) -> c_long { done(rename(text(name), text(new), flags)) }
    unsafe fn vfs_rename_path(name: *const c_char, new: *const c_char) -> c_long { vfs_rename2(name, new, 0) }
    unsafe fn vfs_utimes(name: *const c_char, read: c_long, modified: c_long) -> c_long {
        done(set_times(text(name), unless_negative(read), unless_negative(modified)))
    }
}

export! {
    unsafe fn vfs_stat(name: *const c_char, out: *mut statx) -> c_int { show_status(text(name), true, out) }
    unsafe fn vfs_lstat(name: *const c_char, out: *mut statx) -> c_int { show_status(text(name), false, out) }
    unsafe fn vfs_list(out: *mut vfs_dirent, most: c_int) -> c_int {
        let out = core::slice::from_raw_parts_mut(out, most.max(0) as usize);
        len(list_for_c(b"", out, true)) as c_int
    }
    unsafe fn vfs_list_path(name: *const c_char, out: *mut vfs_dirent, most: c_int) -> c_int {
        if out.is_null() || most <= 0 {
            return -1;
        }
        let name = if name.is_null() || *name == 0 { b"/" } else { text(name) };
        len(list_for_c(name, core::slice::from_raw_parts_mut(out, most as usize), false)) as c_int
    }
}

export! {
    unsafe fn vfs_chdir(name: *const c_char) -> c_int {
        done(binds::resolve(text(name)).and_then(|name| directory::change(&name))) as c_int
    }
}

export! {
    fn files_selftest() { check::run() }
}
