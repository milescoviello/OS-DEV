pub mod limits;
pub mod rights;
pub mod threads;
pub mod trace;

use core::ffi::c_int;

use capi::export;

use crate::bindings::{MAX_APPS, app, apps};
use crate::task::{self, Task};

pub const MOST: usize = MAX_APPS as usize;

/// A place in the process table, which is never freed. The process in it can end and another one can take its place.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Process(*mut app);

fn table() -> *mut app {
    (&raw mut apps).cast()
}

export! {
    fn process_state_start(program: *mut app) {
        let Some(process) = Process::of(program) else { return };
        limits::start(process);
        rights::start(process);
        trace::start(process);
    }
    fn process_state_fork(child: *mut app, parent: *mut app) -> c_int {
        let Some((child, parent)) = Process::of(child).zip(Process::of(parent)) else { return -1 };
        limits::fork(child, parent);
        trace::start(child);
        if rights::fork(child, parent).is_some() { 0 } else { -1 }
    }
}

impl Process {
    pub fn of(program: *mut app) -> Option<Self> {
        (!program.is_null()).then_some(Self(program))
    }

    pub fn current() -> Option<Self> {
        // SAFETY: the running task stays while it runs.
        Self::of(unsafe { task::current().as_ref() }?.proc_.cast())
    }

    pub fn all() -> impl Iterator<Item = Self> {
        // SAFETY: the table has this many places.
        (0..MOST).map(|slot| Self(unsafe { table().add(slot) })).filter(|process| process.is_used())
    }

    pub fn alive() -> impl Iterator<Item = Self> {
        Self::all().filter(|process| !process.has_ended())
    }

    pub fn find(id: c_int) -> Option<Self> {
        Self::all().find(|process| process.id() == id)
    }

    pub fn find_or_current(id: c_int) -> Option<Self> {
        if id == 0 { Self::current() } else { Self::find(id) }
    }

    pub fn slot(self) -> usize {
        (self.0.addr() - table().addr()) / size_of::<app>()
    }

    pub fn as_ptr(self) -> *mut app {
        self.0
    }

    pub fn is_used(self) -> bool {
        self.get(|program| program.used) != 0
    }

    pub fn id(self) -> c_int {
        self.get(|program| program.pid)
    }

    pub fn parent(self) -> c_int {
        self.get(|program| program.parent)
    }

    /// The same process, a parent or a child, which may look into each other's memory.
    pub fn is_close_to(self, other: Self) -> bool {
        self == other || self.parent() == other.id() || other.parent() == self.id()
    }

    pub fn group(self) -> c_int {
        self.get(|program| program.pgid)
    }

    pub fn is_linux(self) -> bool {
        self.get(|program| program.lxabi) != 0
    }

    pub fn has_ended(self) -> bool {
        self.get(|program| program.exited) != 0
    }

    pub fn is_ending(self) -> bool {
        self.has_ended() || self.get(|program| program.kill) != 0
    }

    pub fn is_zombie(self) -> bool {
        self.get(|program| program.zombie) != 0
    }

    pub fn main_task(self) -> *mut Task {
        self.get(|program| program.task)
    }

    pub fn threads(self) -> impl Iterator<Item = *mut Task> {
        (0..self.get(|program| program.thr.len()))
            .map(move |index| self.get(|program| program.thr[index]))
            .filter(|task| !task.is_null())
    }

    pub fn has_more_threads(self) -> bool {
        // SAFETY: a process keeps a thread in its list until the thread is freed.
        self.threads().any(|task| unsafe { task::is_alive(task) })
    }

    /// C changes the table too, so a field is read or written by itself and no reference to it stays.
    pub fn get<T>(self, read: impl FnOnce(&app) -> T) -> T {
        // SAFETY: the table is static, and its fields are plain numbers and pointers.
        read(unsafe { &*self.0 })
    }

    pub fn set(self, write: impl FnOnce(&mut app)) {
        // SAFETY: as in `get`.
        write(unsafe { &mut *self.0 });
    }

    pub fn wake(self) {
        // SAFETY: a process keeps its first task until it leaves the table.
        unsafe { task::wake(self.main_task()) };
    }

    pub fn kill_by(self, signal: c_int) {
        self.set(|program| (program.kill_sig, program.kill) = (signal, 1));
        self.wake();
    }
}
