use super::memory::MEMORY;
use super::overlay::{self, OVERLAY};
use super::system::{self, SYSTEM};
use super::{Error, FileSystem, Path, Result, links, services, snapshots};
use crate::lock::Lock;
use crate::processes::{MOST as MOST_PROCESSES, Process};
use crate::storage::boot_volume::BOOT;
use crate::storage::mount;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    Boot,
    Processes,
    Devices,
    Memory,
    Overlay,
    Mount(usize),
}

#[derive(Clone)]
struct Directory {
    root: Root,
    below: Path,
    /// Stays when the program goes elsewhere: `..` from a mounted volume leads back to it.
    boot_cluster: u32,
}

static OF_KERNEL_TASKS: Lock<Directory> = Lock::new(Directory::START);
static OF_PROCESSES: [Lock<Directory>; MOST_PROCESSES] = [const { Lock::new(Directory::START) }; MOST_PROCESSES];

fn directory_of(process: Option<Process>) -> &'static Lock<Directory> {
    process.map_or(&OF_KERNEL_TASKS, |process| &OF_PROCESSES[process.slot()])
}

impl Directory {
    const START: Self = Self { root: Root::Boot, below: Path::EMPTY, boot_cluster: 0 };

    fn current() -> Self {
        directory_of(Process::current()).lock().clone()
    }

    fn save_for(self, process: Option<Process>) {
        let before = core::mem::replace(&mut *directory_of(process).lock(), self);
        drop(before);
    }

    fn save_as_current(self) {
        self.save_for(Process::current());
    }

    fn find(&self, name: &[u8]) -> Result<(&'static dyn FileSystem, Path)> {
        Ok(match self.root {
            Root::Boot => (&BOOT, Path::new(&[name])?),
            Root::Processes => (&SYSTEM, Path::new(&[b"/proc/", name])?),
            Root::Devices => (&SYSTEM, Path::new(&[b"/dev/", name])?),
            Root::Memory => (&MEMORY, Path::new(&[name])?),
            Root::Overlay => (&OVERLAY, Path::new(&[name])?),
            Root::Mount(index) => (mount::nth(index).ok_or(Error::Failed)?, Path::inside(self.below.bytes(), name)?),
        })
    }
}

fn below<'a>(name: &'a [u8], directory: &[u8]) -> Option<&'a [u8]> {
    match name.strip_prefix(directory)? {
        [] => Some(b""),
        [b'/', rest @ ..] => Some(rest),
        _ => None,
    }
}

fn find_absolute(name: &[u8]) -> Result<(&'static dyn FileSystem, Path)> {
    if let Some(rest) = below(name, b"/dev/shm") {
        return Ok((mount::volatile::shared_memory().ok_or(Error::Full)?, Path::new(&[rest])?));
    }
    if system::owns(name) {
        return Ok((&SYSTEM, Path::new(&[name])?));
    }
    if let Some(rest) = below(name, b"/tmp") {
        return Ok((&MEMORY, Path::new(&[rest])?));
    }
    if let Some(rest) = below(name, b"/over").filter(|_| overlay::is_mounted()) {
        return Ok((&OVERLAY, Path::new(&[rest])?));
    }
    if let Some(rest) = below(name, b"/snap") {
        return Ok((&snapshots::SNAPSHOTS, Path::new(&[rest])?));
    }
    if let Some((service, rest)) = services::find(name) {
        return Ok((service, Path::new(&[rest])?));
    }
    match mount::by_name(&name[1..]) {
        Some((mount, rest)) => Ok((mount, Path::new(&[rest])?)),
        None => Ok((&BOOT, Path::new(&[name])?)),
    }
}

pub fn find(name: &Path) -> Result<(&'static dyn FileSystem, Path)> {
    match name.bytes() {
        name @ [b'/', ..] => find_absolute(name),
        name => Directory::current().find(name),
    }
}

pub fn boot_cluster() -> u32 {
    Directory::current().boot_cluster
}

fn enter_mount(index: usize, start: &Path, rest: &[u8]) -> Result<()> {
    let volume = alloc::format!("/disk{}/", index + 1);
    let real = links::settled(&Path::new(&[volume.as_bytes(), &start.normalized(rest)?])?, true)?;
    let (mount, rest) = real.strip_prefix(b"/").and_then(mount::by_name).ok_or(Error::Failed)?;
    let below = Path::EMPTY.normalized(rest)?;
    if !below.is_empty() && !mount.status(&below, true)?.is_directory() {
        return Err(Error::Failed);
    }
    Directory { root: Root::Mount(mount.index), below, ..Directory::current() }.save_as_current();
    Ok(())
}

pub fn change(name: &Path) -> Result<()> {
    let current = Directory::current();
    let go = |root| {
        Directory { root, below: Path::EMPTY, boot_cluster: current.boot_cluster }.save_as_current();
        Ok(())
    };
    match (name.bytes(), current.root) {
        (b"/proc", _) => return go(Root::Processes),
        (b"/dev", _) => return go(Root::Devices),
        (b"/tmp", _) => return go(Root::Memory),
        (b"/over", _) if overlay::is_mounted() => return go(Root::Overlay),
        ([b'/', absolute @ ..], _) => {
            if let Some((mount, rest)) = mount::by_name(absolute) {
                return enter_mount(mount.index, &Path::EMPTY, rest);
            }
        }
        (b"..", Root::Mount(_)) if current.below.bytes().is_empty() => {}
        (relative, Root::Mount(index)) => return enter_mount(index, &current.below, relative),
        _ => {}
    }
    let boot_cluster = BOOT.directory(name).ok_or(Error::Failed)?;
    Directory { root: Root::Boot, below: Path::EMPTY, boot_cluster }.save_as_current();
    Ok(())
}

pub fn start(process: Process) {
    Directory::START.save_for(Some(process));
}

/// Only volumes that are mounted can be where a program starts.
pub fn set_for(process: Process, path: &[u8]) -> Result<()> {
    let (mount, rest) = path.strip_prefix(b"/").and_then(mount::by_name).ok_or(Error::Failed)?;
    let below = Path::EMPTY.normalized(rest)?;
    Directory { root: Root::Mount(mount.index), below, boot_cluster: 0 }.save_for(Some(process));
    Ok(())
}

pub fn inherit(child: Process) {
    Directory::current().save_for(Some(child));
}
