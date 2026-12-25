use alloc::boxed::Box;
use core::ffi::c_void;
use core::sync::atomic::AtomicUsize;

use super::new::{Plan, create};
use super::*;
use crate::bindings::{smp_thread_fn, smp_thread_t};

const STACK_SIZE: u64 = 64 * 1024;

struct Thread {
    task: *mut Task,
    work: smp_thread_fn,
    argument: *mut c_void,
}

unsafe extern "C" fn run(thread: *mut c_void) {
    // SAFETY: `spawn` passes its own thread, which `join` frees only after this task has ended.
    let thread = unsafe { &*thread.cast::<Thread>() };
    if let Some(work) = thread.work {
        // SAFETY: the caller of `spawn` passed the argument that its function takes.
        unsafe { work(thread.argument) };
    }
}

struct Part<'a> {
    work: &'a (dyn Fn(usize) + Sync),
    index: usize,
}

unsafe extern "C" fn run_part(part: *mut c_void) {
    // SAFETY: `run_in_parallel` passes a part, and keeps it until this thread has ended.
    let part = unsafe { &*part.cast::<Part>() };
    (part.work)(part.index);
}

pub fn run_in_parallel<const THREADS: usize>(work: &(dyn Fn(usize) + Sync)) {
    let parts: [Part; THREADS] = core::array::from_fn(|index| Part { work, index });
    let threads = parts.each_ref().map(|part| {
        // SAFETY: `run_part` takes a part.
        unsafe { smp_thread_spawn(Some(run_part), (&raw const *part).cast_mut().cast()) }
    });
    for thread in threads {
        // SAFETY: the thread was just made, and nobody else knows it.
        unsafe { smp_thread_join(thread) };
    }
}

/// The threads go round every CPU but the first, so that a test with several of them really runs in parallel.
fn spawn(work: smp_thread_fn, argument: *mut c_void) -> Option<Box<Thread>> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let cpu = 1 + NEXT.fetch_add(1, Relaxed) % (cpu::count() - 1);
    let mut thread = Box::new(Thread { task: null_mut(), work, argument });
    let plan = Plan { stack_size: STACK_SIZE, affinity: 1 << cpu, ..Plan::KERNEL };
    // SAFETY: `run` takes a thread.
    thread.task = unsafe { create(run, (&raw mut *thread).cast(), plan) };
    (!thread.task.is_null()).then_some(thread)
}

export! {
    fn smp_thread_yield() { give_way() }
}

export! {
    unsafe fn smp_thread_spawn(work: smp_thread_fn, argument: *mut c_void) -> *mut smp_thread_t {
        if cpu::count() <= 1 {
            if let Some(work) = work {
                work(argument);
            }
            return null_mut();
        }
        spawn(work, argument).map_or(null_mut(), |thread| Box::into_raw(thread).cast())
    }
    unsafe fn smp_thread_join(thread: *mut smp_thread_t) {
        if thread.is_null() {
            return;
        }
        let thread = Box::from_raw(thread.cast::<Thread>());
        while core::sync::atomic::AtomicI32::from_ptr(&raw mut (*thread.task).off_cpu).load(Acquire) == 0 {
            give_way();
        }
        new::free(thread.task);
    }
}
