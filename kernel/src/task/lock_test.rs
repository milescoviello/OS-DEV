use core::ffi::c_void;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, Ordering::*};

use capi::export;

use super::new::{Plan, create};
use super::{sleep_ms, switch};
use crate::cpu;
use crate::lock::{NoInterrupts, TaskLock};
use crate::log;

static LOCK: TaskLock<()> = TaskLock::new(());
static IS_WAITING: AtomicBool = AtomicBool::new(false);
static IS_DONE: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn wait_as_a_system_call_does(_: *mut c_void) {
    let interrupts = NoInterrupts::new();
    IS_WAITING.store(true, Release);
    drop(LOCK.lock());
    drop(interrupts);
    IS_DONE.store(true, Release);
    switch::exit();
}

export! {
    fn lock_selftest() {
        let lock = LOCK.lock();
        let plan = Plan { affinity: 1 << cpu::this(), ..Plan::KERNEL };
        // SAFETY: the task takes no argument.
        if unsafe { create(wait_as_a_system_call_does, null_mut(), plan) }.is_null() {
            return log!("[FAIL] lock: no memory for a second task");
        }
        while !IS_WAITING.load(Acquire) {
            cpu::wait_for_interrupt();
        }
        drop(lock);
        while !IS_DONE.load(Acquire) {
            sleep_ms(1);
        }
        log!("[ ok ] lock: a holder that can run only here goes on while a task without interrupts waits for it");
    }
}
