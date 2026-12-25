use alloc::boxed::Box;
use alloc::vec::Vec;

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::*};

use crate::bindings::{SYS_clone, SYS_join, SYS_set_robust_list, SYS_set_tls, SYS_thread_exit};
use crate::calls::{ask, call};

type Work = Box<dyn FnOnce() + Send>;

extern "C" fn start(work: *mut Work) -> ! {
    // SAFETY: `spawn` made this box, and gave it to this thread alone.
    let work = unsafe { Box::from_raw(work) };
    work();
    exit()
}

pub fn exit() -> ! {
    loop {
        ask(SYS_thread_exit, []);
    }
}

pub fn join(id: u32) -> bool {
    ask(SYS_join, [id.into()]) >= 0
}

/// The stack stays, because the thread stands on it until the kernel has ended it.
pub fn spawn(stack_bytes: usize, work: impl FnOnce() + Send + 'static) -> Option<u32> {
    const ALIGNMENT: usize = 16;
    const RETURN_ADDRESS: usize = 8;
    let mut stack: Vec<u8> = Vec::new();
    if stack.try_reserve_exact(stack_bytes).is_err() {
        return None;
    }
    let end = stack.leak().as_mut_ptr().expose_provenance() + stack_bytes;
    let top = end / ALIGNMENT * ALIGNMENT - RETURN_ADDRESS;
    let work: *mut Work = Box::into_raw(Box::new(Box::new(work)));
    let entry = (start as extern "C" fn(*mut Work) -> !) as usize as u64;
    // SAFETY: the new thread alone uses the stack and the work.
    let id = unsafe { call(SYS_clone, [entry, top as u64, work.expose_provenance() as u64, 0, 0, 0]) };
    u32::try_from(id).ok()
}

/// The `fs` register points there in this thread only.
pub fn set_own_memory(place: &'static AtomicU64) {
    ask(SYS_set_tls, [place.as_ptr().expose_provenance() as u64]);
}

impl Default for HeldLocks {
    fn default() -> Self {
        Self::new()
    }
}

/// The kernel releases these locks when the thread ends, and marks their words with `OWNER_DIED`.
#[repr(C)]
pub struct HeldLocks {
    count: AtomicU32,
    unused: u32,
    words: [AtomicU64; 8],
}

pub const OWNER_DIED: u32 = 0x4000_0000;

impl HeldLocks {
    pub const fn new() -> Self {
        Self { count: AtomicU32::new(0), unused: 0, words: [const { AtomicU64::new(0) }; 8] }
    }

    pub fn hold(&'static self, word: &'static AtomicU32) {
        self.words[0].store(word.as_ptr().expose_provenance() as u64, Relaxed);
        self.count.store(1, Release);
        // SAFETY: the list has the kernel's layout and stays.
        unsafe { call(SYS_set_robust_list, [core::ptr::from_ref(self).expose_provenance() as u64, 0, 0, 0, 0, 0]) };
    }
}
