pub mod board;
pub mod file_lock;
pub mod named_pipe;
pub mod pipe;
pub mod queue;
mod ring;
#[cfg(test)]
mod rules;
pub mod semaphore;
pub mod shared_memory;
pub mod socket;
pub mod system_v;
pub mod terminal;
#[cfg(test)]
mod tests;
pub mod watch;

use core::ffi::{CStr, c_char};

use crate::task::Task;

const NAME: usize = 31;

/// Names longer than this are cut, and two that differ only after the cut are the same name.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Name<const MOST: usize> {
    bytes: [u8; MOST],
    len: usize,
}

impl<const MOST: usize> Name<MOST> {
    const EMPTY: Self = Self { bytes: [0; MOST], len: 0 };

    fn cut(text: &[u8]) -> Option<Self> {
        let mut name = Self::EMPTY;
        name.len = text.len().min(MOST);
        name.bytes[..name.len].copy_from_slice(&text[..name.len]);
        (name.len > 0).then_some(name)
    }

    fn whole(text: &[u8]) -> Option<Self> {
        Self::cut(text).filter(|_| text.len() <= MOST)
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl<const MOST: usize> core::fmt::Display for Name<MOST> {
    fn fmt(&self, out: &mut core::fmt::Formatter) -> core::fmt::Result {
        self.as_bytes().utf8_chunks().try_for_each(|part| out.write_str(part.valid()))
    }
}

/// # Safety
/// `text` is null or a C string.
unsafe fn bytes<'a>(text: *const c_char) -> &'a [u8] {
    // SAFETY: passed on to the caller.
    if text.is_null() { &[] } else { unsafe { CStr::from_ptr(text) }.to_bytes() }
}

pub fn forget(task: *mut Task) {
    board::forget(task);
    crate::descriptors::forget(task);
    crate::futex::forget(task);
    crate::mappings::forget(task);
    crate::processes::trace::forget(task);
    crate::processes::wait::forget(task);
    file_lock::forget(task);
    pipe::forget(task);
    queue::forget(task);
    semaphore::forget(task);
    socket::forget(task);
    system_v::forget(task);
    terminal::forget(task);
}
