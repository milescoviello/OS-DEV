use core::ffi::c_void;
use core::sync::atomic::AtomicUsize;

use super::new::{Plan, create};
use super::*;

struct Part<'a> {
    work: &'a (dyn Fn(usize) + Sync),
    index: usize,
}

unsafe extern "C" fn run(part: *mut c_void) {
    // SAFETY: `run_in_parallel` passes a part, and keeps it until this task has ended.
    let part = unsafe { &*part.cast::<Part>() };
    (part.work)(part.index);
}

/// The tasks go round every CPU but the first, so that a test with several of them really runs in parallel.
fn start(part: &Part) -> *mut Task {
    const STACK_SIZE: u64 = 64 * 1024;
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let cpu = 1 + NEXT.fetch_add(1, Relaxed) % (cpu::count() - 1);
    let plan = Plan { stack_size: STACK_SIZE, affinity: 1 << cpu, ..Plan::KERNEL };
    // SAFETY: `run` takes a part.
    unsafe { create(run, (&raw const *part).cast_mut().cast(), plan) }
}

pub fn run_in_parallel<const TASKS: usize>(work: &(dyn Fn(usize) + Sync)) {
    if cpu::count() <= 1 {
        return (0..TASKS).for_each(work);
    }
    let parts: [Part; TASKS] = core::array::from_fn(|index| Part { work, index });
    let tasks = parts.each_ref().map(start);
    for (index, task) in tasks.into_iter().enumerate() {
        if task.is_null() {
            work(index);
            continue;
        }
        // SAFETY: the task was just made, and only this function frees it.
        while unsafe { AtomicI32::from_ptr(&raw mut (*task).off_cpu) }.load(Acquire) == 0 {
            give_way();
        }
        // SAFETY: as above.
        unsafe { new::free(task) };
    }
}
