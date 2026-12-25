use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::bindings::{SYS_clone, SYS_thread_exit};
use crate::calls::{ask, call};

type Work = Box<dyn FnOnce() + Send>;

extern "C" fn start(work: *mut Work) -> ! {
    // SAFETY: `spawn` made this box, and gave it to this thread alone.
    let work = unsafe { Box::from_raw(work) };
    work();
    loop {
        ask(SYS_thread_exit, []);
    }
}

/// The stack stays, because the thread stands on it until the kernel has ended it.
pub fn spawn(stack_bytes: usize, work: impl FnOnce() + Send + 'static) -> bool {
    const ALIGNMENT: usize = 16;
    const RETURN_ADDRESS: usize = 8;
    let mut stack: Vec<u8> = Vec::new();
    if stack.try_reserve_exact(stack_bytes).is_err() {
        return false;
    }
    let end = stack.leak().as_mut_ptr().expose_provenance() + stack_bytes;
    let top = end / ALIGNMENT * ALIGNMENT - RETURN_ADDRESS;
    let work: *mut Work = Box::into_raw(Box::new(Box::new(work)));
    let entry = (start as extern "C" fn(*mut Work) -> !) as usize as u64;
    // SAFETY: the new thread alone uses the stack and the work.
    unsafe { call(SYS_clone, [entry, top as u64, work.expose_provenance() as u64, 0, 0, 0]) >= 0 }
}
