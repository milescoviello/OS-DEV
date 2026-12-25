use core::ffi::{CStr, c_char, c_int, c_long, c_ulong, c_void};
use core::ptr::null_mut;

use capi::export;
use capi::memory::slice;

use crate::lock::Lock;
use crate::task::{self, Task};
use crate::wait::{Waiters, wait};

const NAME: usize = 63;
const CONTENT: usize = 256;

struct Bytes<const MOST: usize> {
    bytes: [u8; MOST],
    len: usize,
}

impl<const MOST: usize> Bytes<MOST> {
    const EMPTY: Self = Self { bytes: [0; MOST], len: 0 };

    fn cut(bytes: &[u8]) -> Self {
        let mut cut = Self::EMPTY;
        cut.len = bytes.len().min(MOST);
        cut.bytes[..cut.len].copy_from_slice(&bytes[..cut.len]);
        cut
    }

    /// # Safety
    /// `out` has room for `room` bytes.
    unsafe fn copy_to(&self, out: *mut u8, room: usize) -> c_long {
        let len = self.len.min(room);
        // SAFETY: passed on to the caller.
        unsafe { out.copy_from_nonoverlapping(self.bytes.as_ptr(), len) };
        len as c_long
    }
}

enum Request {
    None,
    Asked(Bytes<NAME>),
    Answered(Bytes<CONTENT>),
}

/// One program answers every read under `/fan`, one read at a time.
struct Service {
    server: *mut Task,
    request: Request,
    reader: Waiters,
    waiting_server: Waiters,
}

// SAFETY: the task is only compared, and it is cleared before the task is freed.
unsafe impl Send for Service {}

static SERVICE: Lock<Service> = Lock::new(Service {
    server: null_mut(),
    request: Request::None,
    reader: Waiters::new(),
    waiting_server: Waiters::new(),
});

pub fn forget(task: *mut Task) {
    let mut service = SERVICE.lock();
    service.waiting_server.forget(task);
    service.reader.forget(task);
    if service.server == task {
        service.server = null_mut();
        service.reader.wake();
    }
}

fn ask(name: &[u8]) -> bool {
    let mut service = SERVICE.lock();
    let can_ask = !service.server.is_null() && matches!(service.request, Request::None);
    if can_ask {
        service.request = Request::Asked(Bytes::cut(name));
        service.waiting_server.wake();
    }
    can_ask
}

/// # Safety
/// `out` has room for `room` bytes.
unsafe fn read(name: &[u8], out: *mut u8, room: usize) -> c_long {
    if !ask(name) {
        return -1;
    }
    wait(&SERVICE, |service| {
        service.reader.leave();
        let result = match &service.request {
            // SAFETY: passed on to the caller.
            Request::Answered(content) => unsafe { content.copy_to(out, room) },
            _ if service.server.is_null() => -1,
            _ => {
                service.reader.join();
                return None;
            }
        };
        service.request = Request::None;
        Some(result)
    })
}

/// # Safety
/// `out` has room for `room` bytes.
unsafe fn next_name(out: *mut u8, room: usize) -> c_long {
    wait(&SERVICE, |service| {
        if service.server != task::current() {
            return Some(-1);
        }
        service.waiting_server.leave();
        match &service.request {
            // SAFETY: passed on to the caller.
            Request::Asked(name) => Some(unsafe { name.copy_to(out, room) }),
            _ => {
                service.waiting_server.join();
                None
            }
        }
    })
}

fn answer(content: &[u8]) -> c_long {
    let mut service = SERVICE.lock();
    if service.server != task::current() || !matches!(service.request, Request::Asked(_)) {
        return -1;
    }
    let content = Bytes::cut(content);
    let len = content.len;
    service.request = Request::Answered(content);
    service.reader.wake();
    len as c_long
}

export! {
    fn fanfs_serve() -> c_long {
        SERVICE.lock().server = task::current();
        0
    }
}

export! {
    unsafe fn fanfs_read(name: *const c_char, out: *mut c_void, room: c_ulong) -> c_long {
        read(CStr::from_ptr(name).to_bytes(), out.cast(), room as usize)
    }
    unsafe fn fanfs_wait(name: *mut c_char, room: c_int) -> c_long {
        next_name(name.cast(), usize::try_from(room).unwrap_or(0))
    }
    unsafe fn fanfs_provide(content: *const c_void, len: c_ulong) -> c_long {
        answer(slice(content.cast(), len as usize))
    }
}
