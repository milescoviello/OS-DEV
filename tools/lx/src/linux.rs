use std::ffi::{CString, c_char, c_int, c_void};
use std::io::Error;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};

pub const READ: i32 = 1;
pub const WRITE: i32 = 2;
pub const NOTHING: i32 = 0;

pub const SHARED: i32 = 0x01;
pub const PRIVATE: i32 = 0x02;
pub const FIXED: i32 = 0x10;
pub const ANONYMOUS: i32 = 0x20;
pub const NO_RESERVE: i32 = 0x4000;

pub const DONT_NEED: i32 = 4;

pub const EPERM: i32 = 1;
pub const EINTR: i32 = 4;
pub const ECHILD: i32 = 10;
pub const ESRCH: i32 = 3;
pub const EBADF: i32 = 9;
pub const ENOENT: i32 = 2;
pub const ENXIO: i32 = 6;
pub const EACCES: i32 = 13;
pub const EFAULT: i32 = 14;
pub const ENOTDIR: i32 = 20;
pub const ENOTTY: i32 = 25;
pub const EPIPE: i32 = 32;
pub const ESPIPE: i32 = 29;
pub const E2BIG: i32 = 7;
pub const ENOEXEC: i32 = 8;
pub const ENAMETOOLONG: i32 = 36;
pub const EAGAIN: i32 = 11;
pub const ENOMEM: i32 = 12;
pub const EEXIST: i32 = 17;
pub const EXDEV: i32 = 18;
pub const ELOOP: i32 = 40;
pub const EBUSY: i32 = 16;
pub const ENODEV: i32 = 19;
pub const EISDIR: i32 = 21;
pub const EFBIG: i32 = 27;
pub const ENOSPC: i32 = 28;
pub const EINVAL: i32 = 22;

unsafe extern "C" {
    fn mmap(at: *mut c_void, len: usize, protection: c_int, flags: c_int, file: c_int, offset: i64) -> *mut c_void;
    fn munmap(at: *mut c_void, len: usize) -> c_int;
    fn mprotect(at: *mut c_void, len: usize, protection: c_int) -> c_int;
    fn madvise(at: *mut c_void, len: usize, advice: c_int) -> c_int;
    fn msync(at: *mut c_void, len: usize, flags: c_int) -> c_int;
    fn mremap(start: *mut c_void, old: usize, new: usize, flags: c_int, ...) -> *mut c_void;
    fn memfd_create(name: *const c_char, flags: u32) -> c_int;
    pub fn fcntl(file: c_int, command: c_int, argument: usize) -> c_int;
    fn fork() -> c_int;
    fn waitpid(id: c_int, status: *mut c_int, options: c_int) -> c_int;
    fn _exit(code: c_int) -> !;
    fn kill(id: c_int, signal: c_int) -> c_int;
    #[link_name = "close"]
    fn close_file(file: c_int) -> c_int;
    #[link_name = "read"]
    fn read_file(file: c_int, to: *mut c_void, len: usize) -> isize;
    fn dup(file: c_int) -> c_int;
    fn dup3(file: c_int, to: c_int, flags: c_int) -> c_int;
}

pub fn result(answer: i32) -> Result<i32, i32> {
    if answer < 0 { Err(last_error()) } else { Ok(answer) }
}

pub fn last_error() -> i32 {
    Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Memory that other processes and threads change too, so every access is volatile.
pub struct Map {
    start: *mut u8,
    pub len: usize,
}

// SAFETY: all accesses go through volatile reads and writes of whole bytes or words.
unsafe impl Send for Map {}
// SAFETY: as above.
unsafe impl Sync for Map {}

impl Map {
    pub fn new(len: usize, protection: i32, flags: i32, file: Option<(BorrowedFd, usize)>) -> Result<Self, i32> {
        Self::at(0, len, protection, flags, file)
    }

    pub fn at(
        at: usize,
        len: usize,
        protection: i32,
        flags: i32,
        file: Option<(BorrowedFd, usize)>,
    ) -> Result<Self, i32> {
        let (file, offset) = file.map_or((-1, 0), |(file, offset)| (file.as_raw_fd(), offset));
        // SAFETY: the kernel picks an unused place, or the caller gives one that belongs to a mapping of the probe.
        let start = unsafe { mmap(at as *mut c_void, len, protection, flags, file, offset as i64) };
        if start.addr() == usize::MAX { Err(last_error()) } else { Ok(Self { start: start.cast(), len }) }
    }

    pub fn anonymous(len: usize) -> Self {
        Self::new(len, READ | WRITE, PRIVATE | ANONYMOUS, None).expect("anonymous memory")
    }

    pub fn shared(file: BorrowedFd, len: usize) -> Result<Self, i32> {
        Self::new(len, READ | WRITE, SHARED, Some((file, 0)))
    }

    pub fn address(&self) -> usize {
        self.start.addr()
    }

    pub fn place<T>(&self, offset: usize) -> *mut T {
        assert!(
            offset.checked_add(size_of::<T>()).is_some_and(|end| end <= self.len),
            "{offset} is outside the mapping"
        );
        self.start.wrapping_add(offset).cast()
    }

    pub fn get<T: Copy>(&self, offset: usize) -> T {
        // SAFETY: the place is inside the mapping. A page without access ends the probe with a signal, as in any program.
        unsafe { self.place::<T>(offset).read_volatile() }
    }

    pub fn set<T: Copy>(&self, offset: usize, value: T) {
        // SAFETY: as for `get`.
        unsafe { self.place::<T>(offset).write_volatile(value) }
    }

    pub fn fill_with<T: Copy>(&self, value: impl Fn(usize) -> T) {
        (0..self.len / size_of::<T>()).for_each(|at| self.set(at * size_of::<T>(), value(at)));
    }

    pub fn fill(&self, value: u8) {
        self.fill_with(|_| u64::from_ne_bytes([value; 8]));
    }

    pub fn first_wrong<T: Copy + PartialEq>(&self, wanted: impl Fn(usize) -> T) -> Option<usize> {
        (0..self.len / size_of::<T>())
            .find(|&at| self.get::<T>(at * size_of::<T>()) != wanted(at))
            .map(|at| at * size_of::<T>())
    }

    pub fn holds(&self, value: u8) -> bool {
        self.first_wrong(|_| u64::from_ne_bytes([value; 8])).is_none()
    }

    pub fn protect(&self, offset: usize, len: usize, protection: i32) -> Result<i32, i32> {
        // SAFETY: only this mapping changes, and nothing but volatile accesses depends on it.
        result(unsafe { mprotect(self.start.wrapping_add(offset).cast(), len, protection) })
    }

    pub fn advise(&self, offset: usize, len: usize, advice: i32) -> Result<i32, i32> {
        // SAFETY: as for `protect`.
        result(unsafe { madvise(self.start.wrapping_add(offset).cast(), len, advice) })
    }

    pub fn sync(&self) -> Result<i32, i32> {
        const NOW: i32 = 4;
        self.sync_part(0, self.len, NOW)
    }

    pub fn sync_part(&self, offset: usize, len: usize, how: i32) -> Result<i32, i32> {
        // SAFETY: it only writes to the file.
        result(unsafe { msync(self.start.wrapping_add(offset).cast(), len, how) })
    }

    pub fn move_to(self, len: usize, to: usize) -> Result<Self, i32> {
        const MAY_MOVE_TO_A_PLACE: i32 = 3;
        // SAFETY: the caller gives up what is at the new place, and the old place is not used again.
        let start = unsafe { mremap(self.start.cast(), self.len, len, MAY_MOVE_TO_A_PLACE, to) };
        if start.addr() == usize::MAX {
            return Err(last_error());
        }
        self.forget();
        Ok(Self { start: start.cast(), len })
    }

    pub fn resize(self, len: usize) -> Result<Self, i32> {
        const MAY_MOVE: i32 = 1;
        // SAFETY: the mapping belongs to nobody else, and its old place is not used again.
        let start = unsafe { mremap(self.start.cast(), self.len, len, MAY_MOVE) };
        if start.addr() == usize::MAX {
            return Err(last_error());
        }
        self.forget();
        Ok(Self { start: start.cast(), len })
    }

    pub fn cut(&self, offset: usize, len: usize) -> Result<i32, i32> {
        // SAFETY: the probe does not touch that part any more, or means to find it gone.
        result(unsafe { munmap(self.start.wrapping_add(offset).cast(), len) })
    }

    pub fn forget(self) -> usize {
        let address = self.address();
        std::mem::forget(self);
        address
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        _ = self.cut(0, self.len);
    }
}

pub const CLOSE_ON_EXEC: u32 = 1;
pub const ALLOW_SEALING: u32 = 2;
pub const SEAL_SHRINK: usize = 2;
pub const SEAL_WRITE: usize = 8;

pub fn memory_file(name: &str, flags: u32) -> Result<OwnedFd, i32> {
    let name = CString::new(name).expect("a name without a zero");
    // SAFETY: the name ends with a zero, and nobody else owns the new descriptor.
    unsafe { result(memfd_create(name.as_ptr(), flags)).map(|file| OwnedFd::from_raw_fd(file)) }
}

pub fn control(file: RawFd, command: i32, argument: usize) -> Result<i32, i32> {
    // SAFETY: the commands of the probes take a number.
    result(unsafe { fcntl(file, command, argument) })
}

pub fn add_seals(file: BorrowedFd, seals: usize) -> Result<i32, i32> {
    control(file.as_raw_fd(), 1033, seals)
}

pub fn seals(file: BorrowedFd) -> Result<i32, i32> {
    control(file.as_raw_fd(), 1034, 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Exit(i32),
    Signal(i32),
}

impl Ending {
    fn of(status: i32) -> Self {
        if status & 0x7F == 0 { Self::Exit(status >> 8 & 0xFF) } else { Self::Signal(status & 0x7F) }
    }
}

fn wait_for(id: i32, options: i32) -> Result<(i32, Ending), i32> {
    let mut status = 0;
    // SAFETY: the kernel writes one int.
    result(unsafe { waitpid(id, &mut status, options) }).map(|id| (id, Ending::of(status)))
}

pub fn wait_for_any() -> Result<(i32, Ending), i32> {
    wait_for(-1, 0)
}

pub fn leave(code: i32) -> ! {
    // SAFETY: always sound.
    unsafe { _exit(code) }
}

pub struct Child(pub i32);

impl Child {
    pub fn wait(self) -> Ending {
        wait_for(self.0, 0).expect("wait4").1
    }

    pub fn look(&self) -> Option<Ending> {
        const DO_NOT_WAIT: i32 = 1;
        let (id, ending) = wait_for(self.0, DO_NOT_WAIT).expect("wait4");
        (id == self.0).then_some(ending)
    }

    pub fn id(&self) -> i32 {
        self.0
    }

    pub fn signal(&self, signal: i32) -> Result<i32, i32> {
        // SAFETY: the child belongs to the probe.
        result(unsafe { kill(self.0, signal) })
    }
}

/// The child must not run the destructors and buffers of the parent, so it leaves at once.
pub fn in_child(run: impl FnOnce() -> i32) -> Child {
    // SAFETY: the child uses its copy of the memory, and leaves before anything of the parent's frame runs in it.
    let id = unsafe { fork() };
    assert!(id >= 0, "fork: error {}", last_error());
    if id == 0 {
        leave(run());
    }
    Child(id)
}

pub const F_GETFD: i32 = 1;
pub const F_GETFL: i32 = 3;
pub const F_SETFL: i32 = 4;
pub const O_NONBLOCK: i32 = 0o4000;
pub const O_CLOEXEC: i32 = 0o2_000_000;

pub fn close(file: RawFd) {
    // SAFETY: the descriptor belongs to the probe, which does not use it any more.
    unsafe { close_file(file) };
}

pub fn duplicate(file: RawFd, to: Option<RawFd>, flags: i32) -> Result<i32, i32> {
    // SAFETY: the numbers the probes ask for are unused.
    result(unsafe { to.map_or_else(|| dup(file), |to| dup3(file, to, flags)) })
}

pub fn read(file: RawFd, to: &mut [u8]) -> Result<usize, i32> {
    // SAFETY: the kernel writes at most that many bytes.
    let len = unsafe { read_file(file, to.as_mut_ptr().cast(), to.len()) };
    usize::try_from(len).map_err(|_| last_error())
}

#[repr(C)]
pub struct Part {
    pub start: *mut c_void,
    pub len: usize,
}
