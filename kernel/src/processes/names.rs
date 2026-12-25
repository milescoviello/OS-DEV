use core::ffi::{c_char, c_int, c_long, c_ulong};
use core::sync::atomic::{AtomicU8, Ordering::Relaxed};

use capi::export;
use capi::memory::text;

use super::{MOST, Process};
use crate::bindings::app;
use crate::files::Path;
use crate::user;

/// Ends with a zero, because C keeps pointers to it. One that changes meanwhile can be read half old and half new.
pub struct Name<const SIZE: usize>([AtomicU8; SIZE]);

#[derive(Clone, Copy)]
pub struct Copied<const SIZE: usize>([u8; SIZE]);

const LONGEST_TITLE: usize = 24;

pub type Title = Copied<LONGEST_TITLE>;

pub struct Names {
    pub title: Name<LONGEST_TITLE>,
    pub path: Name<256>,
    pub argument: Name<128>,
    pub directory: Name<160>,
}

static NAMES: [Names; MOST] = [const { Names::new() }; MOST];

pub fn names(process: Process) -> &'static Names {
    &NAMES[process.slot()]
}

impl<const SIZE: usize> Name<SIZE> {
    const fn new() -> Self {
        Self([const { AtomicU8::new(0) }; SIZE])
    }

    pub fn set(&self, text: &[u8]) {
        let bytes = text.iter().take(SIZE - 1).copied().chain(core::iter::repeat(0));
        self.0.iter().zip(bytes).for_each(|(place, byte)| place.store(byte, Relaxed));
    }

    pub fn get(&self) -> Copied<SIZE> {
        Copied(self.0.each_ref().map(|place| place.load(Relaxed)))
    }

    fn as_ptr(&self) -> *const c_char {
        self.0.as_ptr().cast()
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

impl<const SIZE: usize> core::ops::Deref for Copied<SIZE> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.0.split(|&byte| byte == 0).next().unwrap_or_default()
    }
}

impl Names {
    const fn new() -> Self {
        Self { title: Name::new(), path: Name::new(), argument: Name::new(), directory: Name::new() }
    }

    pub fn change(&self, title: &[u8], path: &[u8], argument: &[u8]) {
        self.title.set(title);
        self.path.set(path);
        self.argument.set(argument);
    }

    pub fn start(&self) {
        self.change(b"", b"", b"");
        self.directory.set(b"/");
    }

    pub fn fork(&self, parent: &Self) {
        const LONGEST_KEPT: usize = 16;
        let title = parent.title.get();
        self.change(&title[..title.len().min(LONGEST_KEPT)], b"?", &parent.argument.get());
        let end = title.len().min(LONGEST_KEPT);
        for (place, &byte) in self.title.0[end..].iter().zip(b" (fork)") {
            place.store(byte, Relaxed);
        }
        self.directory.set(&parent.directory.get());
    }
}

pub fn enter_directory(process: Process, name: &[u8]) -> Option<()> {
    let directory = &names(process).directory;
    let start = if name.starts_with(b"/") { Path::EMPTY } else { Path::new(&[&directory.get()]).ok()? };
    let path = start.normalized(name).ok()?;
    let root: &[u8] = if path.bytes().starts_with(b"/") { b"" } else { b"/" };
    directory.set(Path::new(&[root, path.bytes()]).ok()?.bytes());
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
    let title = &names(process).title;
    let signal = &process.0.signal_when_parent_ends;
    let mut name = [0; LONGEST_NAME];
    match option {
        SET_SIGNAL_WHEN_PARENT_ENDS => signal.store(address as c_int, Relaxed),
        SIGNAL_WHEN_PARENT_ENDS => {
            user::write(address, &signal.load(Relaxed).to_ne_bytes()).then_some(())?;
        }
        SET_NAME => {
            for (at, byte) in (address..).zip(name[..LONGEST_NAME - 1].iter_mut()) {
                user::read(at, core::slice::from_mut(byte)).then_some(())?;
                if *byte == 0 {
                    break;
                }
            }
            title.set(name.split(|&byte| byte == 0).next()?);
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

fn name_of<const SIZE: usize>(
    program: *mut app,
    name: impl Fn(&'static Names) -> &'static Name<SIZE>,
) -> *const c_char {
    Process::of(program).map_or(c"".as_ptr(), |process| name(names(process)).as_ptr())
}

pub fn prctl(option: c_int, address: u64) -> c_long {
    Process::current().and_then(|process| control(process, option, address)).map_or(-1, |()| 0)
}

export! {
    fn app_title(program: *mut app) -> *const c_char { name_of(program, |names| &names.title) }
    fn app_exe_str(program: *mut app) -> *const c_char { name_of(program, |names| &names.path) }
    fn app_cwd_str(program: *mut app) -> *const c_char { name_of(program, |names| &names.directory) }
}

/// # Safety
/// `out` has `room` bytes.
pub unsafe fn copy_out(name: &[u8], out: *mut c_char, room: usize) -> usize {
    let Some(most) = room.checked_sub(1) else { return 0 };
    let len = name.len().min(most);
    // SAFETY: passed on to the caller.
    unsafe {
        out.cast::<u8>().copy_from_nonoverlapping(name.as_ptr(), len);
        out.add(len).write(0);
    }
    len
}

export! {
    unsafe fn app_chdir_track(name: *const c_char) {
        if let Some(process) = Process::current() {
            enter_directory(process, text(name));
        }
    }
    unsafe fn app_getcwd(out: *mut c_char, room: c_ulong) -> c_long {
        let Some(process) = Process::current() else { return -1 };
        let directory = names(process).directory.get();
        if (directory.len() as u64) < room { copy_out(&directory, out, room as usize) as c_long } else { -1 }
    }
}
