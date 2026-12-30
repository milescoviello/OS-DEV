pub mod binds;
pub mod check;
pub mod directory;
pub mod links;
mod memory;
pub mod open_path;
pub mod overlay;
mod path;
pub mod records;
mod services;
pub mod shared_pages;
mod snapshots;
pub mod system;
pub mod volumes;
pub mod watch;

use core::ffi::{c_int, c_long};

use crate::processes::{Process, names::names};
use crate::storage::mount;
use crate::trace;
use abi::statx;
pub use directory::boot_cluster;
pub use disk::ext2::Time;
use disk::ext2::{Space, WayOut};
use open_path::Place;
pub use path::Path;
pub use shared_pages::{punch, read_at, resize, write, write_at};
pub use system::window::Window;

#[derive(Clone, Copy, Debug)]
pub struct Extent {
    pub logical: u64,
    pub physical: u64,
    pub length: u64,
}

pub type Result<T> = core::result::Result<T, Error>;

const LINKS_TO_FOLLOW: usize = 8;
const SECTOR: u64 = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Failed,
    Full,
    Exists,
    Unsupported,
    IsDirectory,
    NotDirectory,
    NotEmpty,
    IntoItself,
    TooManyLinks,
    LeadsAway,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Times {
    pub read: Time,
    pub changed: Time,
    pub modified: Time,
    pub made: Option<Time>,
}

impl Times {
    pub const NONE: Self =
        Self { read: Time::at_second(0), changed: Time::at_second(0), modified: Time::at_second(0), made: None };

    pub fn all_at(time: Time) -> Self {
        Self { read: time, changed: time, modified: time, made: Some(time) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
    Link,
    Device,
    Disk,
}

#[derive(Clone, Copy)]
pub struct Status {
    pub mode: u32,
    pub links: u32,
    pub size: u64,
    pub times: Times,
    pub inode: u32,
    pub device: u64,
    pub user: u32,
    pub group: u32,
    pub sectors: Option<u32>,
}

pub struct Entry<'a> {
    pub name: &'a [u8],
    pub inode: u32,
    pub size: u64,
    pub is_directory: bool,
    pub kind: u8,
    pub date_and_time: (u16, u16),
}

pub struct Run {
    pub offset_in_file: u64,
    pub offset_on_disk: u64,
    pub bytes: u64,
}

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
    fn make_device(&self, _: &Path, _is_disk: bool, _number: [u32; 2]) -> Result<()> {
        Err(Error::Unsupported)
    }
    fn make_socket(&self, _: &Path) -> Result<()> {
        Err(Error::Unsupported)
    }
    fn make_pipe(&self, _: &Path) -> Result<()> {
        Err(Error::Unsupported)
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
    fn set_times(&self, _: &Path, _read: Option<Time>, _modified: Option<Time>) -> Result<()> {
        Err(Error::Failed)
    }
    fn set_permissions(&self, _: &Path, _: u16) -> Result<()> {
        Err(Error::Failed)
    }
    fn set_owner(&self, _: &Path, _user: Option<u32>, _group: Option<u32>) -> Result<()> {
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
    fn space(&self) -> Option<Space> {
        None
    }
    fn is_ready(&self, _: &Path) -> bool {
        true
    }
    fn target(&self, _: &Path) -> Option<Path> {
        None
    }
    fn mount_with_inodes(&self) -> Option<usize> {
        None
    }
    fn place_of_link(&self, _: &Path) -> Result<Place> {
        Err(Error::Failed)
    }
    fn way_out(&self, _: &Path) -> Result<Option<WayOut>> {
        Ok(None)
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
            Kind::Disk => 0x6000,
        };
        let mode = kind | permissions;
        Self { mode, links: 1, size: 0, times: Times::NONE, inode: 0, device: 0, user: 0, group: 0, sectors: None }
    }

    pub fn is_directory(&self) -> bool {
        self.mode & Self::KIND == 0x4000
    }

    pub fn is_file(&self) -> bool {
        self.mode & Self::KIND == 0x8000
    }

    fn shown(&self, path: &Path) -> statx {
        let inode = inode_of(self, path);
        statx {
            stx_mode: self.mode,
            stx_nlink: if self.is_directory() { self.links.max(2) } else { self.links },
            stx_size: self.size,
            stx_blocks: self.size.div_ceil(SECTOR),
            stx_mtime: self.times.modified.seconds.cast_unsigned(),
            stx_ctime: self.times.changed.seconds.cast_unsigned(),
            stx_atime: self.times.read.seconds.cast_unsigned(),
            stx_ino: inode,
            stx_blksize: SECTOR as u32,
            stx_rdev: self.device,
        }
    }
}

impl<'a> Entry<'a> {
    pub fn new(name: &'a [u8], size: u64) -> Self {
        Self { name, inode: 0, size, is_directory: false, kind: 0, date_and_time: (0, 0) }
    }
}

#[derive(Clone, Copy)]
enum Change {
    Content,
    Facts,
    Made,
    MadeLink,
    MadeDirectory,
    Removed { is_directory: bool },
}

impl Change {
    fn letter(self) -> u8 {
        match self {
            Self::Content | Self::Facts | Self::Made => b'w',
            Self::MadeLink => b'l',
            Self::MadeDirectory => b'm',
            Self::Removed { .. } => b'd',
        }
    }

    fn told(self) -> u32 {
        match self {
            Self::Content => watch::WRITTEN,
            Self::Facts => watch::FACTS_CHANGED,
            Self::Made | Self::MadeLink => watch::MADE,
            Self::MadeDirectory => watch::MADE | watch::IS_DIRECTORY,
            Self::Removed { is_directory: true } => watch::REMOVED | watch::IS_DIRECTORY,
            Self::Removed { is_directory: false } => watch::REMOVED,
        }
    }
}

fn on<T>(name: &[u8], mut run: impl FnMut(&dyn FileSystem, &Path) -> Result<T>) -> Result<T> {
    links::follow(name, |_, system, path| run(system, path))
}

fn change<T>(name: &[u8], kind: Change, run: impl Fn(&dyn FileSystem, &Path) -> Result<T>) -> Result<T> {
    let (name, keeps_files, result) =
        links::follow(name, |name, system, path| Ok((name.clone(), system.keeps_files(), run(system, path)?)))?;
    if keeps_files {
        trace::file_changed(kind.letter(), name.as_c());
        let is_of_directory =
            matches!(kind, Change::Facts) && watch::is_wanted(kind.told()) && is_directory(name.bytes());
        watch::tell(kind.told() | if is_of_directory { watch::IS_DIRECTORY } else { 0 }, name.bytes());
    }
    Ok(result)
}

fn is_directory(name: &[u8]) -> bool {
    status(name, false).is_ok_and(|(status, _)| status.is_directory())
}

fn change_both(
    name: &[u8],
    new: &[u8],
    kind: u8,
    run: impl FnOnce(&dyn FileSystem, &Path, &Path) -> Result<()>,
) -> Result<(Path, Path)> {
    let settled = |name| binds::resolve(&links::settled(name, false)?);
    let (name, new) = (settled(name)?, settled(new)?);
    let ((system, path), (new_system, new_path)) = (directory::find(&name)?, directory::find(&new)?);
    if !core::ptr::addr_eq(system, new_system) {
        return Err(Error::Failed);
    }
    run(system, &path, &new_path)?;
    trace::file_changed(kind, new.as_c());
    Ok((name, new))
}

fn on_target<T>(name: &[u8], mut run: impl FnMut(&dyn FileSystem, &Path) -> Result<T>) -> Result<T> {
    let mut target = None;
    for _ in 0..=LINKS_TO_FOLLOW {
        let name = target.as_ref().map_or(name, Path::bytes);
        let found = links::follow(name, |_, system, path| match system.target(path) {
            Some(target) => Ok(Err(target)),
            None => run(system, path).map(Ok),
        })?;
        match found {
            Ok(found) => return Ok(found),
            Err(next) => target = Some(next),
        }
    }
    Err(Error::Failed)
}

fn read_stored(name: &[u8], offset: u64, out: &mut [u8]) -> Result<usize> {
    on_target(name, |system, path| system.read(path, offset, out))
}

pub fn read_once(name: &[u8], out: &mut [u8]) -> Result<usize> {
    on_target(name, |system, path| system.read_once(path, out))
}

fn store(name: &[u8], data: &[u8]) -> Result<usize> {
    let is_new = watch::is_anything_wanted() && status(name, true).is_err();
    let len =
        change(name, if is_new { Change::Made } else { Change::Content }, |system, path| system.write(path, data))?;
    if is_new && !data.is_empty() {
        watch::tell(watch::WRITTEN, binds::resolve(name)?.bytes());
    }
    Ok(len)
}

fn store_at(name: &[u8], offset: u64, data: &[u8]) -> Result<usize> {
    on(name, |system, path| system.write_at(path, offset, data))
}

fn resize_stored(name: &[u8], size: u64) -> Result<()> {
    change(name, Change::Content, |system, path| system.resize(path, size))
}

pub fn set_times(name: &[u8], read: Option<Time>, modified: Option<Time>) -> Result<()> {
    change(name, Change::Facts, |system, path| system.set_times(path, read, modified))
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
    if !watch::is_anything_wanted() {
        return change(name, Change::Removed { is_directory: false }, |system, path| system.remove(path));
    }
    let (is_directory, is_open) = (is_directory(name), open_path::is_in_use(name));
    change(name, Change::Removed { is_directory }, |system, path| system.remove(path))?;
    let name = binds::resolve(name)?;
    // A file loses one of its links, and a directory all that it is.
    if !is_directory {
        watch::tell_itself(watch::FACTS_CHANGED, name.bytes());
    }
    if !is_open {
        watch::tell_gone(name.bytes());
    }
    Ok(())
}

pub fn status(name: &[u8], follows: bool) -> Result<(Status, Path)> {
    links::follow(name, |name, system, path| Ok((system.status(path, follows)?, name.clone())))
}

pub fn is_in_memory(name: &[u8]) -> bool {
    let mount = on(name, |system, path| system.status(path, true).map(|_| system.mount_with_inodes()));
    mount.is_ok_and(|mount| mount.is_some_and(mount::volatile::is_one))
}

pub fn status_and_place(name: &[u8]) -> Result<(Status, Option<Place>)> {
    on(name, |system, path| {
        let status = system.status(path, true)?;
        let mount = system.mount_with_inodes().filter(|_| status.is_file());
        Ok((status, mount.map(|mount| Place { mount, inode: status.inode })))
    })
}

pub fn forget_cached(name: &[u8]) {
    if let Some((mount, _)) = name.strip_prefix(b"/").and_then(mount::by_name) {
        mount.forget_cached();
    }
}

pub fn list(name: &[u8], show: &mut dyn FnMut(&Entry) -> bool) -> Result<()> {
    on(name, |system, path| system.list(path, show))
}

pub fn make_directory(name: &[u8]) -> Result<()> {
    change(name, Change::MadeDirectory, |system, path| system.make_directory(path))
}

pub fn make_link(name: &[u8], target: &[u8]) -> Result<()> {
    change(name, Change::MadeLink, |system, path| system.make_link(path, target))
}

pub fn make_device(name: &[u8], is_disk: bool, number: [u32; 2]) -> Result<()> {
    change(name, Change::Made, |system, path| system.make_device(path, is_disk, number))
}

pub fn make_socket(name: &[u8]) -> Result<()> {
    change(name, Change::Made, |system, path| system.make_socket(path))
}

pub fn make_pipe(name: &[u8]) -> Result<()> {
    change(name, Change::Made, |system, path| system.make_pipe(path))
}

pub fn read_link(name: &[u8], out: &mut [u8]) -> Result<usize> {
    on(name, |system, path| system.read_link(path, out))
}

pub fn add_name(name: &[u8], new: &[u8]) -> Result<()> {
    let (name, new) = change_both(name, new, b'l', |system, path, new| system.add_name(path, new))?;
    watch::tell_itself(watch::FACTS_CHANGED, name.bytes());
    watch::tell(watch::MADE, new.bytes());
    Ok(())
}

pub fn rename(name: &[u8], new: &[u8], flags: c_int) -> Result<()> {
    const EXCHANGES: c_int = 2;
    let exchanges = flags == EXCHANGES;
    let places = [(open_path::place_of(name), new), (open_path::place_of(new).filter(|_| exchanges), name)];
    let is_watched = watch::is_anything_wanted();
    let has_replaced = is_watched && !exchanges && status(new, false).is_ok();
    let flag = |name| if is_watched && is_directory(name) { watch::IS_DIRECTORY } else { 0 };
    let flags_there = [flag(name), flag(new)];
    let (from, to) = change_both(name, new, b'r', |system, path, new| system.rename(path, new, flags))?;
    if exchanges {
        for (name, flag) in [&from, &to].into_iter().zip(flags_there) {
            watch::tell(watch::MOVED_AWAY | flag, name.bytes());
        }
        for (name, flag) in [&to, &from].into_iter().zip(flags_there) {
            watch::tell(watch::MOVED_HERE | flag, name.bytes());
        }
    } else {
        watch::tell_moved(from.bytes(), to.bytes(), flags_there[0], has_replaced);
    }
    for (place, name) in places {
        if let (Some(place), Ok(name)) = (place, Path::new(&[name])) {
            open_path::has_new_name(place, &name);
        }
    }
    for directory in Process::alive().map(|process| &names(process).directory) {
        if !directory.follow(from.bytes(), to.bytes()) && exchanges {
            directory.follow(to.bytes(), from.bytes());
        }
    }
    Ok(())
}

pub fn set_permissions(name: &[u8], permissions: u16) -> Result<()> {
    change(name, Change::Facts, |system, path| system.set_permissions(path, permissions))
}

/// A program that watches the directory has heard of the new file, and nobody changed it since.
pub fn set_up_new(name: &[u8], owners: Option<[u32; 2]>, permissions: Option<u16>) -> Result<()> {
    on(name, |system, path| {
        owners.map_or(Ok(()), |[user, group]| system.set_owner(path, Some(user), Some(group)))?;
        permissions.map_or(Ok(()), |permissions| system.set_permissions(path, permissions))
    })
}

pub fn set_owner(name: &[u8], user: c_long, group: c_long) -> Result<()> {
    let (user, group) = (unless_negative(user), unless_negative(group));
    change(name, Change::Facts, |system, path| system.set_owner(path, user, group))
}

fn punch_stored(name: &[u8], offset: u64, len: u64) -> Result<i64> {
    change(name, Change::Content, |system, path| system.punch(path, offset, len)).map(i64::from)
}

pub fn attribute(name: &[u8], attribute: &[u8], out: &mut [u8]) -> Result<usize> {
    on(name, |system, path| system.attribute(path, attribute, out))
}

pub fn list_attributes(name: &[u8], out: &mut [u8]) -> Result<usize> {
    on(name, |system, path| system.list_attributes(path, out))
}

pub fn set_attribute(name: &[u8], attribute: &[u8], value: &[u8]) -> Result<usize> {
    change(name, Change::Facts, |system, path| system.set_attribute(path, attribute, Some(value))).map(|()| value.len())
}

pub fn remove_attribute(name: &[u8], attribute: &[u8]) -> Result<()> {
    change(name, Change::Facts, |system, path| system.set_attribute(path, attribute, None))
}

pub fn space(name: &[u8]) -> Option<Space> {
    on(name, |system, path| system.status(path, true).map(|_| system.space())).ok()?
}

/// Files that nothing waits for are always ready, even when they are not there.
pub fn is_ready(name: &[u8]) -> bool {
    on(name, |system, path| Ok(system.is_ready(path))).unwrap_or(true)
}

/// A file system without inodes gets numbers that stay the same for a path.
pub fn inode_of(status: &Status, path: &Path) -> u32 {
    if status.inode == 0 { path.hash() } else { status.inode }
}

pub fn shown_status(name: &[u8], follows: bool) -> Option<statx> {
    let (status, path) = status(name, follows).ok()?;
    Some(status.shown(&path))
}

pub fn list_runs(name: &[u8], out: &mut [Extent]) -> Option<usize> {
    let mut places = out.iter_mut();
    let mut count = 0;
    let listed = on(name, |system, path| {
        system.list_runs(path, &mut |run| {
            let Some(place) = places.next() else { return false };
            *place = Extent { logical: run.offset_in_file, physical: run.offset_on_disk, length: run.bytes };
            count += 1;
            true
        })
    });
    listed.ok().map(|()| count)
}

fn unless_negative<T: TryFrom<u64>>(value: c_long) -> Option<T> {
    u64::try_from(value).ok().and_then(|value| T::try_from(value).ok())
}
