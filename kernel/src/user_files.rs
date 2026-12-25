use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};
use core::ptr::null_mut;

use capi::export;
use capi::memory::{slice, slice_mut};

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

    fn copy_to(&self, out: &mut [u8]) -> usize {
        let len = self.len.min(out.len());
        out[..len].copy_from_slice(&self.bytes[..len]);
        len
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

pub fn read(name: &[u8], out: &mut [u8]) -> Option<usize> {
    if !ask(name) {
        return None;
    }
    wait(&SERVICE, |service| {
        service.reader.leave();
        let result = match &service.request {
            Request::Answered(content) => Some(content.copy_to(out)),
            _ if service.server.is_null() => None,
            _ => {
                service.reader.join();
                return None;
            }
        };
        service.request = Request::None;
        Some(result)
    })
}

fn next_name(out: &mut [u8]) -> Option<usize> {
    wait(&SERVICE, |service| {
        if service.server != task::current() {
            return Some(None);
        }
        service.waiting_server.leave();
        match &service.request {
            Request::Asked(name) => Some(Some(name.copy_to(out))),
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
    unsafe fn fanfs_wait(name: *mut c_char, room: c_int) -> c_long {
        let out = slice_mut(name.cast(), usize::try_from(room).unwrap_or(0));
        next_name(out).map_or(-1, |len| len as c_long)
    }
    unsafe fn fanfs_provide(content: *const c_void, len: c_ulong) -> c_long {
        answer(slice(content.cast(), len as usize))
    }
}
