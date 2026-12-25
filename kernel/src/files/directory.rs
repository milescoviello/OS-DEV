use core::ffi::{c_char, c_int};

use super::memory::MEMORY;
use super::overlay::{self, OVERLAY};
use super::system::{self, SYSTEM};
use super::{Error, FileSystem, Path, Result, services, snapshots};
use crate::bindings::{app_current, app_cwd_load, app_cwd_save, app_t};
use crate::lock::Lock;
use crate::storage::boot_volume::BOOT;
use crate::storage::mount;

const LONGEST_BELOW: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    Boot,
    Processes,
    Devices,
    Memory,
    Overlay,
    Mount(usize),
}

#[derive(Clone, Copy)]
struct Directory {
    root: Root,
    below: Path,
    /// Stays when the program goes elsewhere: `..` from a mounted volume leads back to it.
    boot_cluster: u32,
}

static OF_KERNEL_TASKS: Lock<Directory> =
    Lock::new(Directory { root: Root::Boot, below: Path::EMPTY, boot_cluster: 0 });

/// The C keeps this number with each program.
impl Root {
    const FIRST_MOUNT: c_int = 4;
    const OVERLAY: c_int = 50;

    fn from_number(number: c_int) -> Self {
        match number {
            1 => Self::Processes,
            2 => Self::Devices,
            3 => Self::Memory,
            Self::OVERLAY => Self::Overlay,
            number @ Self::FIRST_MOUNT.. => Self::Mount((number - Self::FIRST_MOUNT) as usize),
            _ => Self::Boot,
        }
    }

    fn number(self) -> c_int {
        match self {
            Self::Boot => 0,
            Self::Processes => 1,
            Self::Devices => 2,
            Self::Memory => 3,
            Self::Overlay => Self::OVERLAY,
            Self::Mount(index) => Self::FIRST_MOUNT + index as c_int,
        }
    }
}

impl Directory {
    fn of(program: *mut app_t) -> Self {
        if program.is_null() {
            return *OF_KERNEL_TASKS.lock();
        }
        let (mut root, mut below, mut boot_cluster) = (0, [0; LONGEST_BELOW], 0);
        // SAFETY: the caller passes a program that stays, and `below` has the room that it says.
        unsafe {
            app_cwd_load(
                program,
                &raw mut root,
                below.as_mut_ptr().cast::<c_char>(),
                LONGEST_BELOW as c_int,
                &raw mut boot_cluster,
            );
        }
        let below = below.split(|&byte| byte == 0).next().unwrap_or_default();
        Self { root: Root::from_number(root), below: Path::new(&[below]).unwrap_or(Path::EMPTY), boot_cluster }
    }

    fn save(&self, program: *mut app_t) -> Result<()> {
        if self.below.bytes().len() >= LONGEST_BELOW {
            return Err(Error::Failed);
        }
        if program.is_null() {
            *OF_KERNEL_TASKS.lock() = *self;
        } else {
            // SAFETY: the caller passes a program that stays.
            unsafe { app_cwd_save(program, self.root.number(), self.below.as_c().as_ptr(), self.boot_cluster) };
        }
        Ok(())
    }

    fn current() -> Self {
        // SAFETY: only looks up the running program, which stays while it runs this.
        Self::of(unsafe { app_current() })
    }

    fn save_as_current(&self) -> Result<()> {
        // SAFETY: as in `current`.
        self.save(unsafe { app_current() })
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

fn enter_mount(index: usize, start: Path, rest: &[u8]) -> Result<()> {
    let below = start.normalized(rest)?;
    let is_directory =
        below.bytes().is_empty() || mount::nth(index).ok_or(Error::Failed)?.status(&below, true)?.is_directory();
    if !is_directory {
        return Err(Error::Failed);
    }
    Directory { root: Root::Mount(index), below, ..Directory::current() }.save_as_current()
}

pub fn change(name: &Path) -> Result<()> {
    let current = Directory::current();
    let go = |root| Directory { root, below: Path::EMPTY, ..current }.save_as_current();
    match (name.bytes(), current.root) {
        (b"/proc", _) => return go(Root::Processes),
        (b"/dev", _) => return go(Root::Devices),
        (b"/tmp", _) => return go(Root::Memory),
        (b"/over", _) if overlay::is_mounted() => return go(Root::Overlay),
        ([b'/', absolute @ ..], _) => {
            if let Some((mount, rest)) = mount::by_name(absolute) {
                return enter_mount(mount.index, Path::EMPTY, rest);
            }
        }
        (b"..", Root::Mount(_)) if current.below.bytes().is_empty() => {}
        (relative, Root::Mount(index)) => return enter_mount(index, current.below, relative),
        _ => {}
    }
    let boot_cluster = BOOT.directory(name).ok_or(Error::Failed);
    Directory { root: Root::Boot, below: Path::EMPTY, boot_cluster: boot_cluster? }.save_as_current()
}

/// Only volumes that are mounted can be where a program starts.
pub fn set_for(program: *mut app_t, path: &[u8]) -> Result<()> {
    let (mount, rest) = path.strip_prefix(b"/").and_then(mount::by_name).ok_or(Error::Failed)?;
    let below = Path::EMPTY.normalized(rest)?;
    Directory { root: Root::Mount(mount.index), below, boot_cluster: 0 }.save(program)
}

pub fn inherit(child: *mut app_t) {
    _ = Directory::current().save(child);
}
