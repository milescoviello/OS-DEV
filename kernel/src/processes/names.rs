use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicU8, Ordering::Relaxed};

use super::{MOST, Process};
use crate::files::Path;
use crate::lock::Lock;
use crate::{task, user};

/// One that changes meanwhile can be read half old and half new.
pub struct Name<const SIZE: usize>([AtomicU8; SIZE]);

#[derive(Clone, Copy)]
pub struct Copied<const SIZE: usize>([u8; SIZE]);

const LONGEST_TITLE: usize = 24;
const LINUX_NAME: usize = 16;
pub const ROOM_FOR_ARGUMENT: usize = 4096;

pub type Title = Copied<LONGEST_TITLE>;
pub type LinuxName = Copied<LINUX_NAME>;

pub struct Names {
    pub title: Name<LONGEST_TITLE>,
    pub in_linux: Name<LINUX_NAME>,
    pub path: SharedPath,
    pub argument: Name<ROOM_FOR_ARGUMENT>,
    pub directory: SharedPath,
    pub root: SharedPath,
}

pub struct SharedPath(Lock<Path>);

static NAMES: [Names; MOST] = [const { Names::new() }; MOST];

pub fn names(process: Process) -> &'static Names {
    &NAMES[process.slot()]
}

impl SharedPath {
    const fn new() -> Self {
        Self(Lock::new(Path::EMPTY))
    }

    pub fn set(&self, path: Path) {
        let before = core::mem::replace(&mut *self.0.lock(), path);
        drop(before);
    }

    pub fn get(&self) -> Path {
        self.0.lock().clone()
    }

    pub fn follow(&self, from: &[u8], to: &[u8]) -> bool {
        let path = self.get();
        let Some(rest @ ([] | [b'/', ..])) = path.bytes().strip_prefix(from) else { return false };
        if let Ok(new) = Path::new(&[to, rest]) {
            self.set(new);
        }
        true
    }
}

impl<const SIZE: usize> Name<SIZE> {
    pub const fn new() -> Self {
        Self([const { AtomicU8::new(0) }; SIZE])
    }

    fn is_empty(&self) -> bool {
        self.0[0].load(Relaxed) == 0
    }

    pub fn set(&self, text: &[u8]) {
        if text.is_empty() && self.is_empty() {
            return;
        }
        let bytes = text.iter().take(SIZE - 1).copied().chain(core::iter::repeat(0));
        self.0.iter().zip(bytes).for_each(|(place, byte)| place.store(byte, Relaxed));
    }

    pub fn get(&self) -> Copied<SIZE> {
        Copied(self.0.each_ref().map(|place| place.load(Relaxed)))
    }
}

#[cfg(test)]
impl<const SIZE: usize> Copied<SIZE> {
    pub fn new(text: &[u8]) -> Self {
        let name = Name::new();
        name.set(text);
        name.get()
    }
}

impl<const SIZE: usize> Copied<SIZE> {
    pub fn whole(self) -> [u8; SIZE] {
        self.0
    }
}

impl<const SIZE: usize> From<[u8; SIZE]> for Copied<SIZE> {
    fn from(bytes: [u8; SIZE]) -> Self {
        Self(bytes)
    }
}

impl<const SIZE: usize> core::ops::Deref for Copied<SIZE> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.0.split(|&byte| byte == 0).next().unwrap_or_default()
    }
}

impl Names {
    const fn new() -> Self {
        Self {
            title: Name::new(),
            in_linux: Name::new(),
            path: SharedPath::new(),
            argument: Name::new(),
            directory: SharedPath::new(),
            root: SharedPath::new(),
        }
    }

    pub fn change(&self, title: &[u8], path: &[u8], argument: &[u8]) {
        self.title.set(title);
        self.in_linux.set(title.rsplit(|&byte| byte == b'/').next().unwrap_or_default());
        self.path.set(Path::new(&[path]).unwrap_or(Path::EMPTY));
        self.argument.set(argument);
    }

    pub fn start(&self) {
        self.change(b"", b"", b"");
        self.directory.set(Path::new(&[b"/"]).unwrap_or(Path::EMPTY));
        self.root.set(Path::EMPTY);
    }

    pub fn fork(&self, parent: &Self) {
        const LONGEST_KEPT: usize = 16;
        let title = parent.title.get();
        self.change(&title[..title.len().min(LONGEST_KEPT)], &parent.path.get(), &parent.argument.get());
        self.in_linux.set(&own_name(parent));
        let end = title.len().min(LONGEST_KEPT);
        for (place, &byte) in self.title.0[end..].iter().zip(b" (fork)") {
            place.store(byte, Relaxed);
        }
        self.directory.set(parent.directory.get());
        self.root.set(parent.root.get());
    }
}

pub fn own_name(names: &Names) -> LinuxName {
    let own = task::name();
    if own.is_empty() { names.in_linux.get() } else { own }
}

pub fn rename_own_thread(process: Process, name: &[u8]) {
    task::rename(name);
    if process.main_task() == task::current() {
        names(process).in_linux.set(name);
    }
}

pub fn enter_directory(process: Process, name: &[u8]) -> Option<()> {
    let directory = &names(process).directory;
    let start = if name.starts_with(b"/") { Path::EMPTY } else { directory.get() };
    let path = start.normalized(name).ok()?;
    let root: &[u8] = if path.bytes().starts_with(b"/") { b"" } else { b"/" };
    directory.set(Path::new(&[root, path.bytes()]).ok()?);
    Some(())
}

/// The room has to hold the zero behind it too.
pub fn write_directory(process: Process, out: &mut [u8]) -> Option<usize> {
    let directory = names(process).directory.get();
    let (text, end) = out.split_at_mut_checked(directory.len())?;
    *end.first_mut()? = 0;
    text.copy_from_slice(&directory);
    Some(directory.len())
}

/// The numbers are Linux's.
fn control(process: Process, option: c_int, address: u64) -> Option<()> {
    const SET_SIGNAL_WHEN_PARENT_ENDS: c_int = 1;
    const SIGNAL_WHEN_PARENT_ENDS: c_int = 2;
    const SET_NAME: c_int = 15;
    const NAME: c_int = 16;
    const LONGEST_NAME: usize = 16;
    let Names { title, in_linux, .. } = names(process);
    let mut name = [0; LONGEST_NAME];
    match option {
        SET_SIGNAL_WHEN_PARENT_ENDS => process.set_signal_when_parent_ends(address as c_int),
        SIGNAL_WHEN_PARENT_ENDS => {
            user::write(address, &process.signal_when_parent_ends().to_ne_bytes()).then_some(())?;
        }
        SET_NAME => {
            for (at, byte) in (address..).zip(name[..LONGEST_NAME - 1].iter_mut()) {
                user::read(at, core::slice::from_mut(byte)).then_some(())?;
                if *byte == 0 {
                    break;
                }
            }
            title.set(name.split(|&byte| byte == 0).next()?);
            in_linux.set(&title.get());
        }
        NAME => {
            let own = title.get();
            let len = own.len().min(LONGEST_NAME - 1);
            name[..len].copy_from_slice(&own[..len]);
            user::write(address, &name[..=len]).then_some(())?;
        }
        _ => return None,
    }
    Some(())
}

pub fn prctl(option: c_int, address: u64) -> c_long {
    Process::current().and_then(|process| control(process, option, address)).map_or(-1, |()| 0)
}
